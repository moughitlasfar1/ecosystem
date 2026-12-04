#!/usr/bin/env python3
"""Local mock PC/TV WebSocket server for independent UI and protocol testing.

Implements:
- JSON Schema validation against `/proto/events.json`
- 6-digit PIN pairing handshake & Ed25519 public key exchange simulation
- Low-latency `ack` responses when `seq` is provided
- Multi-peer broadcast for `clipboard_sync` and `cast_intent`
"""

from __future__ import annotations

import argparse
import asyncio
import json
import time
from typing import Any

from schema_validator import load_schemas, validate_against_schema
from ws_proto import WebSocketConnection, start_ws_server


def now_ms() -> int:
    return int(time.time() * 1000)


class MockEcosystemServer:
    def __init__(
        self,
        *,
        device_id: str = "pc-mock-001",
        pin: str = "123456",
        quiet: bool = False,
    ) -> None:
        self.device_id = device_id
        self.pin = pin
        self.quiet = quiet
        self.public_key = "MOCK_PC_ED25519_PUBLIC_KEY_BASE64_0000000000=="
        self.events_schema = load_schemas()["events.json"]
        self.clients: set[WebSocketConnection] = set()
        self.received_events: list[dict[str, Any]] = []
        self.paired_devices: dict[str, dict[str, Any]] = {}
        self.clipboard_value: str = ""
        self.active_notifications: dict[str, dict[str, Any]] = {}

    def _log(self, msg: str) -> None:
        if not self.quiet:
            print(f"[MockServer] {msg}")

    async def handle_client(self, conn: WebSocketConnection) -> None:
        self.clients.add(conn)
        self._log(f"Peer connected: {conn.peername}")

        # Emit an initial discovery_beacon so connecting UIs see server metadata immediately
        beacon = {
            "type": "discovery_beacon",
            "device_id": self.device_id,
            "timestamp": now_ms(),
            "device_name": "Mock-Ecosystem-PC",
            "device_type": "pc",
            "ip": "127.0.0.1",
            "port": 8900,
            "fingerprint": self.public_key[:12],
        }
        await conn.send_text(json.dumps(beacon))

        try:
            while True:
                raw = await conn.recv_text()
                if raw is None:
                    break
                await self._process_raw(conn, raw)
        finally:
            self.clients.discard(conn)
            await conn.close()
            self._log(f"Peer disconnected: {conn.peername}")

    async def _process_raw(self, conn: WebSocketConnection, raw: str) -> None:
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

        self.received_events.append(msg)
        msg_type = msg["type"]

        if msg_type == "pair_request":
            accepted = msg["pin"] == self.pin
            if accepted:
                self.paired_devices[msg["device_id"]] = {
                    "device_name": msg["device_name"],
                    "device_type": msg["device_type"],
                    "public_key": msg["public_key"],
                }
            reply = {
                "type": "pair_response",
                "device_id": self.device_id,
                "timestamp": now_ms(),
                "accepted": accepted,
                **({"public_key": self.public_key} if accepted else {"reason": "Invalid 6-digit pairing PIN"}),
            }
            await conn.send_text(json.dumps(reply))
            return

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
        for peer in list(self.clients):
            if peer is exclude or peer.closed:
                continue
            try:
                await peer.send_text(payload)
            except Exception:
                self.clients.discard(peer)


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
