#!/usr/bin/env python3
"""Hardened local mock PC/TV WebSocket server (v2 Mutual Auth + X25519 + ChaCha20-Poly1305)."""

from __future__ import annotations

import argparse
import asyncio
import base64
import hmac
import json
import os
import secrets
import time
from dataclasses import dataclass
from typing import Any

from ed25519_pure import Ed25519Keypair, verify_ed25519
from schema_validator import load_schemas, validate_against_schema
from secure_channel_py import (
    BASELINE_V10_CAPS,
    DEFAULT_PC_CAPS,
    PROTOCOL_MAJOR,
    PROTOCOL_MINOR,
    SUPPORTED_RANGE,
    SecureChannelPy,
    hello_caps_hash,
    intersect_caps,
    server_handshake_transcript,
    x25519_keygen,
)
from ws_proto import WebSocketConnection, start_ws_server

MAX_PIN_ATTEMPTS = 5
PIN_COOLDOWN_SECS = 30.0


def now_ms() -> int:
    return int(time.time() * 1000)


@dataclass
class _ConnState:
    server_nonce: bytes
    eph_priv: bytes | None
    eph_pub: bytes
    server_hello_hash: bytes
    channel: SecureChannelPy | None = None
    negotiated_caps: list[str] | None = None
    authenticated_device_id: str | None = None
    session_token: str | None = None


class MockEcosystemServer:
    def __init__(
        self,
        *,
        device_id: str = "pc-mock-001",
        pin: str = "123456",
        quiet: bool = False,
        cooldown_secs: float = PIN_COOLDOWN_SECS,
        pairing_open: bool = True,
    ) -> None:
        self.device_id = device_id
        self.pin = pin
        self.pairing_open = pairing_open
        self.quiet = quiet
        self.cooldown_secs = cooldown_secs
        self.failed_attempts = 0
        self.cooldown_until = 0.0
        self.keypair = Ed25519Keypair()
        self.public_key = self.keypair.public_b64
        self.events_schema = load_schemas()["events.json"]
        self.clients: dict[WebSocketConnection, _ConnState] = {}
        self.received_events: list[dict[str, Any]] = []
        self.paired_devices: dict[str, dict[str, Any]] = {}
        self.active_sessions: dict[str, str] = {}
        self.clipboard_value: str = ""
        self.active_notifications: dict[str, dict[str, Any]] = {}

    def _log(self, msg: str) -> None:
        if not self.quiet:
            print(f"[MockServer] {msg}")

    def _rotate_pin(self) -> str:
        self.pin = f"{secrets.randbelow(1_000_000):06d}"
        return self.pin

    async def _send_encrypted(self, conn: WebSocketConnection, cstate: _ConnState, obj: dict[str, Any]) -> None:
        assert cstate.channel is not None
        counter, ct = cstate.channel.encrypt_text(json.dumps(obj))
        await conn.send_text(
            json.dumps(
                {
                    "type": "encrypted_frame",
                    "device_id": self.device_id,
                    "timestamp": now_ms(),
                    "counter": counter,
                    "ciphertext": ct,
                }
            )
        )

    async def handle_client(self, conn: WebSocketConnection) -> None:
        eph_priv, eph_pub = x25519_keygen()
        srv_nonce = os.urandom(32)
        srv_caps = list(DEFAULT_PC_CAPS)
        srv_hh = hello_caps_hash(PROTOCOL_MAJOR, PROTOCOL_MINOR, srv_caps)
        cstate = _ConnState(
            server_nonce=srv_nonce,
            eph_priv=eph_priv,
            eph_pub=eph_pub,
            server_hello_hash=srv_hh,
            negotiated_caps=list(BASELINE_V10_CAPS),
        )
        self.clients[conn] = cstate
        self._log(f"Peer connected: {conn.peername}")

        beacon = {
            "type": "discovery_beacon",
            "device_id": self.device_id,
            "timestamp": now_ms(),
            "device_name": "Mock-Ecosystem-PC",
            "device_type": "pc",
            "ip": "127.0.0.1",
            "port": 8900,
            "fingerprint": self.keypair.fingerprint,
            "app_version": "0.5.0",
        }
        await conn.send_text(json.dumps(beacon))

        transcript = server_handshake_transcript(self.device_id, srv_nonce, eph_pub, srv_hh)
        challenge = {
            "type": "auth_challenge",
            "device_id": self.device_id,
            "timestamp": now_ms(),
            "nonce": base64.b64encode(srv_nonce).decode("ascii"),
            "ephemeral_pubkey": base64.b64encode(eph_pub).decode("ascii"),
            "server_pubkey": self.public_key,
            "server_signature": self.keypair.sign_b64(transcript),
            "proto": {"major": PROTOCOL_MAJOR, "minor": PROTOCOL_MINOR},
            "caps": srv_caps,
            "app_version": "0.5.0",
        }
        await conn.send_text(json.dumps(challenge))

        try:
            while True:
                raw = await conn.recv_text()
                if raw is None:
                    break
                await self._process_raw(conn, cstate, raw)
        finally:
            if cstate.session_token:
                self.active_sessions.pop(cstate.session_token, None)
            self.clients.pop(conn, None)
            await conn.close()
            self._log(f"Peer disconnected: {conn.peername}")

    async def _process_raw(self, conn: WebSocketConnection, cstate: _ConnState, raw: str) -> None:
        try:
            outer = json.loads(raw)
        except json.JSONDecodeError:
            return

        if cstate.channel is None:
            if outer.get("type") == "key_exchange":
                proto = outer.get("proto")
                if proto is None:
                    cstate.negotiated_caps = intersect_caps(DEFAULT_PC_CAPS, BASELINE_V10_CAPS)
                    srv_hh_bind = None
                    cli_hh_bind = None
                else:
                    if int(proto.get("major", 0)) != PROTOCOL_MAJOR:
                        err_msg = {
                            "type": "error",
                            "device_id": self.device_id,
                            "timestamp": now_ms(),
                            "code": "E_PROTOCOL_VERSION",
                            "message": f"Unsupported protocol major version {proto.get('major')}.{proto.get('minor')} (supported: {SUPPORTED_RANGE})",
                            "supported_range": SUPPORTED_RANGE,
                            "retryable": False,
                        }
                        if "id" in outer:
                            err_msg["ref"] = outer["id"]
                        await conn.send_text(json.dumps(err_msg))
                        await conn.close()
                        return
                    cli_caps = outer.get("caps") or list(BASELINE_V10_CAPS)
                    cstate.negotiated_caps = intersect_caps(DEFAULT_PC_CAPS, cli_caps)
                    srv_hh_bind = cstate.server_hello_hash
                    cli_hh_bind = hello_caps_hash(proto["major"], proto["minor"], cli_caps)

                cli_pub = base64.b64decode(outer["ephemeral_pubkey"])
                cli_nonce = base64.b64decode(outer["client_nonce"])
                assert cstate.eph_priv is not None
                cstate.channel = SecureChannelPy.derive(
                    is_server=True,
                    my_x25519_priv=cstate.eph_priv,
                    my_x25519_pub=cstate.eph_pub,
                    peer_x25519_pub=cli_pub,
                    server_id=self.device_id,
                    server_ed25519_pub=self.keypair.public_bytes,
                    server_nonce=cstate.server_nonce,
                    client_nonce=cli_nonce,
                    server_hello_hash=srv_hh_bind,
                    client_hello_hash=cli_hh_bind,
                )
                cstate.eph_priv = None
                return
            if "seq" in outer:
                await conn.send_text(
                    json.dumps(
                        {
                            "type": "ack",
                            "device_id": self.device_id,
                            "timestamp": now_ms(),
                            "ack_seq": outer["seq"],
                            "status": "error",
                            "error": "encryption_required",
                        }
                    )
                )
            return

        if outer.get("type") != "encrypted_frame":
            await conn.close()
            return

        try:
            plaintext = cstate.channel.decrypt_text(outer["counter"], outer["ciphertext"])
            msg = json.loads(plaintext)
        except Exception:
            await conn.close()
            return

        errors = validate_against_schema(msg, self.events_schema)
        if errors:
            if "seq" in msg:
                await self._send_encrypted(
                    conn,
                    cstate,
                    {
                        "type": "ack",
                        "device_id": self.device_id,
                        "timestamp": now_ms(),
                        "ack_seq": msg["seq"],
                        "status": "error",
                        "error": "; ".join(errors),
                    },
                )
            return

        msg_type = msg["type"]
        source_id = msg["device_id"]
        binding = cstate.channel.channel_binding

        if msg_type == "auth_response":
            peer = self.paired_devices.get(source_id)
            ok = peer is not None and verify_ed25519(peer["public_key"], binding, msg["signature"])
            if ok:
                token = secrets.token_hex(32)
                cstate.authenticated_device_id = source_id
                cstate.session_token = token
                self.active_sessions[token] = source_id
                reply = {
                    "type": "auth_result",
                    "device_id": self.device_id,
                    "timestamp": now_ms(),
                    "authenticated": True,
                    "session_token": token,
                    "negotiated_caps": cstate.negotiated_caps or list(BASELINE_V10_CAPS),
                }
            else:
                reply = {
                    "type": "auth_result",
                    "device_id": self.device_id,
                    "timestamp": now_ms(),
                    "authenticated": False,
                    "reason": "Ed25519 signature verification failed or peer not paired",
                }
            await self._send_encrypted(conn, cstate, reply)
            return

        if msg_type == "pair_request":
            if not verify_ed25519(msg["public_key"], binding, msg["signature"]):
                await self._send_encrypted(
                    conn,
                    cstate,
                    {
                        "type": "pair_response",
                        "device_id": self.device_id,
                        "timestamp": now_ms(),
                        "accepted": False,
                        "reason": "Proof-of-possession signature verification failed",
                    },
                )
                return

            if not self.pairing_open:
                await self._send_encrypted(
                    conn,
                    cstate,
                    {
                        "type": "pair_response",
                        "device_id": self.device_id,
                        "timestamp": now_ms(),
                        "accepted": False,
                        "reason": "Pairing mode is closed",
                    },
                )
                return

            now_mono = time.monotonic()
            if now_mono < self.cooldown_until:
                rem = max(1, int(self.cooldown_until - now_mono))
                await self._send_encrypted(
                    conn,
                    cstate,
                    {
                        "type": "pair_response",
                        "device_id": self.device_id,
                        "timestamp": now_ms(),
                        "accepted": False,
                        "reason": f"Too many failed PIN attempts. PIN rotated — retry in {rem}s",
                    },
                )
                return

            if not hmac.compare_digest(msg["pin"], self.pin):
                self.failed_attempts += 1
                if self.failed_attempts >= MAX_PIN_ATTEMPTS:
                    self._rotate_pin()
                    self.failed_attempts = 0
                    self.cooldown_until = now_mono + self.cooldown_secs
                    reason = f"Too many failed PIN attempts. PIN rotated — retry in {int(self.cooldown_secs)}s"
                else:
                    reason = "Invalid 6-digit pairing PIN"
                await self._send_encrypted(
                    conn,
                    cstate,
                    {
                        "type": "pair_response",
                        "device_id": self.device_id,
                        "timestamp": now_ms(),
                        "accepted": False,
                        "reason": reason,
                    },
                )
                return

            self._rotate_pin()
            self.failed_attempts = 0
            self.cooldown_until = 0.0
            self.paired_devices[source_id] = {
                "device_name": msg["device_name"],
                "device_type": msg["device_type"],
                "public_key": msg["public_key"],
            }
            token = secrets.token_hex(32)
            cstate.authenticated_device_id = source_id
            cstate.session_token = token
            self.active_sessions[token] = source_id
            await self._send_encrypted(
                conn,
                cstate,
                {
                    "type": "pair_response",
                    "device_id": self.device_id,
                    "timestamp": now_ms(),
                    "accepted": True,
                    "public_key": self.public_key,
                    "session_token": token,
                    "negotiated_caps": cstate.negotiated_caps or list(BASELINE_V10_CAPS),
                },
            )
            return

        if cstate.authenticated_device_id != source_id or source_id not in self.paired_devices:
            if "seq" in msg:
                await self._send_encrypted(
                    conn,
                    cstate,
                    {
                        "type": "ack",
                        "device_id": self.device_id,
                        "timestamp": now_ms(),
                        "ack_seq": msg["seq"],
                        "status": "error",
                        "error": "unauthenticated",
                    },
                )
            return

        self.received_events.append(msg)

        if msg_type == "clipboard_sync":
            self.clipboard_value = msg["payload"]
            await self._broadcast(msg, exclude=conn)
        elif msg_type == "cast_intent":
            await self._broadcast(msg, exclude=conn)
        elif msg_type == "notification_mirror":
            nid = msg["notification_id"]
            if msg.get("dismissed", False):
                self.active_notifications.pop(nid, None)
            else:
                self.active_notifications[nid] = msg
            await self._broadcast(msg, exclude=conn)

        if "seq" in msg:
            await self._send_encrypted(
                conn,
                cstate,
                {
                    "type": "ack",
                    "device_id": self.device_id,
                    "timestamp": now_ms(),
                    "ack_seq": msg["seq"],
                    "status": "ok",
                },
            )

    async def _broadcast(self, msg: dict[str, Any], *, exclude: WebSocketConnection | None = None) -> None:
        for peer, pstate in list(self.clients.items()):
            if peer is exclude or peer.closed or pstate.authenticated_device_id is None or pstate.channel is None:
                continue
            try:
                await self._send_encrypted(peer, pstate, msg)
            except Exception:
                self.clients.pop(peer, None)


async def _run_cli(host: str, port: int, pin: str) -> None:
    mock = MockEcosystemServer(pin=pin)
    server = await start_ws_server(host, port, mock.handle_client)
    print(f"[MockServer] Listening on ws://{host}:{port} (Pairing PIN: {pin})")
    async with server:
        await server.serve_forever()


def main() -> None:
    parser = argparse.ArgumentParser(description="Run Ecosystem mock WebSocket receiver")
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=8900)
    parser.add_argument("--pin", default="123456")
    args = parser.parse_args()
    try:
        asyncio.run(_run_cli(args.host, args.port, args.pin))
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
