#!/usr/bin/env python3
"""Hardened local mock PC/TV WebSocket server for independent UI and protocol testing.

Implements full security parity with PC Hub and Android TV LocalPeerServer:
- Rejects browser-originated WebSocket upgrades (403 Forbidden)
- Sends per-connection 32-byte random `auth_challenge` nonce
- Verifies real RFC 8032 Ed25519 signatures (proof-of-possession on `pair_request` and stored-key on `auth_response`)
- Constant-time PIN comparison with 5-attempt lockout, automatic PIN rotation & cooldown
- Gates all operational events and outbound broadcasts behind authenticated sessions
- JSON Schema validation against `/proto/events.json`
"""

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
from ws_proto import WebSocketConnection, start_ws_server

MAX_PIN_ATTEMPTS = 5
PIN_COOLDOWN_SECS = 30.0


def now_ms() -> int:
    return int(time.time() * 1000)


@dataclass
class _ConnState:
    nonce: bytes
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
    ) -> None:
        self.device_id = device_id
        self.pin = pin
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

    async def handle_client(self, conn: WebSocketConnection) -> None:
        cstate = _ConnState(nonce=os.urandom(32))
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
        }
        await conn.send_text(json.dumps(beacon))

        challenge = {
            "type": "auth_challenge",
            "device_id": self.device_id,
            "timestamp": now_ms(),
            "nonce": base64.b64encode(cstate.nonce).decode("ascii"),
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
            msg = json.loads(raw)
        except json.JSONDecodeError as exc:
            self._log(f"Invalid JSON: {exc}")
            return

        errors = validate_against_schema(msg, self.events_schema)
        if errors:
            self._log(f"Schema validation error: {errors}")
            if "seq" in msg:
                await conn.send_text(
                    json.dumps(
                        {
                            "type": "ack",
                            "device_id": self.device_id,
                            "timestamp": now_ms(),
                            "ack_seq": msg["seq"],
                            "status": "error",
                            "error": "; ".join(errors),
                        }
                    )
                )
            return

        msg_type = msg["type"]
        source_id = msg["device_id"]

        if msg_type == "auth_response":
            peer = self.paired_devices.get(source_id)
            ok = peer is not None and verify_ed25519(
                peer["public_key"], cstate.nonce, msg["signature"]
            )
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
                }
            else:
                reply = {
                    "type": "auth_result",
                    "device_id": self.device_id,
                    "timestamp": now_ms(),
                    "authenticated": False,
                    "reason": "Ed25519 signature verification failed or peer not paired",
                }
            await conn.send_text(json.dumps(reply))
            return

        if msg_type == "pair_request":
            if not verify_ed25519(msg["public_key"], cstate.nonce, msg["signature"]):
                reply = {
                    "type": "pair_response",
                    "device_id": self.device_id,
                    "timestamp": now_ms(),
                    "accepted": False,
                    "reason": "Proof-of-possession signature verification failed",
                }
                await conn.send_text(json.dumps(reply))
                return

            now_mono = time.monotonic()
            if now_mono < self.cooldown_until:
                rem = max(1, int(self.cooldown_until - now_mono))
                reply = {
                    "type": "pair_response",
                    "device_id": self.device_id,
                    "timestamp": now_ms(),
                    "accepted": False,
                    "reason": f"Too many failed PIN attempts. PIN rotated — retry in {rem}s",
                }
                await conn.send_text(json.dumps(reply))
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
                reply = {
                    "type": "pair_response",
                    "device_id": self.device_id,
                    "timestamp": now_ms(),
                    "accepted": False,
                    "reason": reason,
                }
                await conn.send_text(json.dumps(reply))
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
            reply = {
                "type": "pair_response",
                "device_id": self.device_id,
                "timestamp": now_ms(),
                "accepted": True,
                "public_key": self.public_key,
                "session_token": token,
            }
            await conn.send_text(json.dumps(reply))
            return

        # Strict authentication gate for all non-auth events
        if cstate.authenticated_device_id != source_id or source_id not in self.paired_devices:
            if "seq" in msg:
                await conn.send_text(
                    json.dumps(
                        {
                            "type": "ack",
                            "device_id": self.device_id,
                            "timestamp": now_ms(),
                            "ack_seq": msg["seq"],
                            "status": "error",
                            "error": "unauthenticated",
                        }
                    )
                )
            return

        self.received_events.append(msg)

        if msg_type == "clipboard_sync":
            self.clipboard_value = msg["payload"]
            await self._broadcast(raw, exclude=conn)
        elif msg_type == "cast_intent":
            await self._broadcast(raw, exclude=conn)
        elif msg_type == "notification_mirror":
            nid = msg["notification_id"]
            if msg.get("dismissed", False):
                self.active_notifications.pop(nid, None)
            else:
                self.active_notifications[nid] = msg
            await self._broadcast(raw, exclude=conn)

        if "seq" in msg:
            ack = {
                "type": "ack",
                "device_id": self.device_id,
                "timestamp": now_ms(),
                "ack_seq": msg["seq"],
                "status": "ok",
            }
            await conn.send_text(json.dumps(ack))

    async def _broadcast(self, payload: str, *, exclude: WebSocketConnection | None = None) -> None:
        for peer, pstate in list(self.clients.items()):
            if peer is exclude or peer.closed or pstate.authenticated_device_id is None:
                continue
            try:
                await peer.send_text(payload)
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
