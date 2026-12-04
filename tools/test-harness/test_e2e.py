#!/usr/bin/env python3
"""Automated QA & End-to-End Integration Test Suite for Ecosystem Workspace.

Verifies:
1. All JSON Schemas in `/proto/` parse cleanly and enforce valid/invalid payloads.
2. Discovery beacon delivery upon WebSocket connection.
3. 6-digit PIN pairing handshake (rejection on wrong PIN, acceptance & key exchange on valid PIN).
4. Remote touchpad & keyboard events (`mouse_move`, `mouse_click`, `mouse_scroll`, `text_input`, `key_action`).
5. Bidirectional clipboard sync broadcast between Phone and PC peers.
6. LAN `cast_intent` delivery from Sender to Android TV peer.
7. Low-latency input streaming budget (p95 < 20 ms on loopback).
"""

from __future__ import annotations

import asyncio
import json
import sys
import unittest

from latency_bench import run_benchmark
from mock_server import MockEcosystemServer, now_ms
from schema_validator import load_schemas, validate_against_schema
from ws_proto import connect_ws, start_ws_server


class EcosystemE2ETests(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self) -> None:
        self.mock = MockEcosystemServer(pin="482910", quiet=True)
        self.server = await start_ws_server("127.0.0.1", 0, self.mock.handle_client)
        self.port = self.server.sockets[0].getsockname()[1]

    async def asyncTearDown(self) -> None:
        self.server.close()
        await self.server.wait_closed()

    def test_01_proto_schemas_reject_invalid_messages(self) -> None:
        schemas = load_schemas()
        events_schema = schemas["events.json"]

        # Valid mouse_move
        valid = {"type": "mouse_move", "device_id": "phone-1", "timestamp": now_ms(), "dx": 5, "dy": -3}
        self.assertEqual(validate_against_schema(valid, events_schema), [])

        # Missing required dy
        invalid_move = {"type": "mouse_move", "device_id": "phone-1", "timestamp": now_ms(), "dx": 5}
        self.assertNotEqual(validate_against_schema(invalid_move, events_schema), [])

        # Invalid 5-digit PIN in pair_request
        invalid_pin = {
            "type": "pair_request",
            "device_id": "phone-1",
            "timestamp": now_ms(),
            "pin": "12345",
            "device_name": "Phone",
            "device_type": "phone",
            "public_key": "K" * 44,
        }
        self.assertNotEqual(validate_against_schema(invalid_pin, events_schema), [])

    async def test_02_discovery_and_pairing_handshake(self) -> None:
        phone = await connect_ws("127.0.0.1", self.port)
        try:
            beacon = json.loads(await phone.recv_text() or "{}")
            self.assertEqual(beacon["type"], "discovery_beacon")
            self.assertEqual(beacon["device_type"], "pc")

            # Wrong PIN must be rejected
            await phone.send_text(
                json.dumps(
                    {
                        "type": "pair_request",
                        "device_id": "phone-01",
                        "timestamp": now_ms(),
                        "pin": "000000",
                        "device_name": "Pixel 9",
                        "device_type": "phone",
                        "public_key": "P" * 44,
                    }
                )
            )
            bad_reply = json.loads(await phone.recv_text() or "{}")
            self.assertEqual(bad_reply["type"], "pair_response")
            self.assertFalse(bad_reply["accepted"])

            # Correct PIN must be accepted and return receiver Ed25519 public key
            await phone.send_text(
                json.dumps(
                    {
                        "type": "pair_request",
                        "device_id": "phone-01",
                        "timestamp": now_ms(),
                        "pin": "482910",
                        "device_name": "Pixel 9",
                        "device_type": "phone",
                        "public_key": "P" * 44,
                    }
                )
            )
            ok_reply = json.loads(await phone.recv_text() or "{}")
            self.assertEqual(ok_reply["type"], "pair_response")
            self.assertTrue(ok_reply["accepted"])
            self.assertIn("public_key", ok_reply)
            self.assertIn("phone-01", self.mock.paired_devices)
        finally:
            await phone.close()

    async def test_03_input_clipboard_and_cast_end_to_end(self) -> None:
        phone = await connect_ws("127.0.0.1", self.port)
        tv = await connect_ws("127.0.0.1", self.port)
        try:
            # Drain initial beacons
            await phone.recv_text()
            await tv.recv_text()

            # 1) Touchpad + keyboard input packets
            events = [
                {"type": "mouse_move", "device_id": "phone-01", "timestamp": now_ms(), "seq": 1, "dx": 14.2, "dy": -7.8},
                {"type": "mouse_click", "device_id": "phone-01", "timestamp": now_ms(), "seq": 2, "button": "left", "state": "click"},
                {"type": "mouse_scroll", "device_id": "phone-01", "timestamp": now_ms(), "seq": 3, "dx": 0, "dy": -4},
                {"type": "text_input", "device_id": "phone-01", "timestamp": now_ms(), "seq": 4, "text": "Antigravity"},
                {"type": "key_action", "device_id": "phone-01", "timestamp": now_ms(), "seq": 5, "key": "DpadCenter"},
            ]
            for ev in events:
                await phone.send_text(json.dumps(ev))
                ack = json.loads(await phone.recv_text() or "{}")
                self.assertEqual(ack["type"], "ack")
                self.assertEqual(ack["ack_seq"], ev["seq"])
                self.assertEqual(ack["status"], "ok")

            # 2) Clipboard sync propagates to connected peer
            await phone.send_text(
                json.dumps(
                    {
                        "type": "clipboard_sync",
                        "device_id": "phone-01",
                        "timestamp": now_ms(),
                        "seq": 6,
                        "mime_type": "text/plain",
                        "payload": "https://ecosystem.local/shared-note",
                    }
                )
            )
            cb_ack = json.loads(await phone.recv_text() or "{}")
            self.assertEqual(cb_ack["ack_seq"], 6)
            tv_cb = json.loads(await asyncio.wait_for(tv.recv_text(), timeout=1.0) or "{}")
            self.assertEqual(tv_cb["type"], "clipboard_sync")
            self.assertEqual(tv_cb["payload"], "https://ecosystem.local/shared-note")
            self.assertEqual(self.mock.clipboard_value, "https://ecosystem.local/shared-note")

            # 3) LAN media cast intent propagates to Android TV peer
            await phone.send_text(
                json.dumps(
                    {
                        "type": "cast_intent",
                        "device_id": "phone-01",
                        "timestamp": now_ms(),
                        "seq": 7,
                        "url": "http://192.168.1.42:8901/media/token-123",
                        "media_type": "video",
                        "action": "play",
                        "title": "Vacation_4K.mp4",
                        "position_ms": 0,
                    }
                )
            )
            cast_ack = json.loads(await phone.recv_text() or "{}")
            self.assertEqual(cast_ack["ack_seq"], 7)
            tv_cast = json.loads(await asyncio.wait_for(tv.recv_text(), timeout=1.0) or "{}")
            self.assertEqual(tv_cast["type"], "cast_intent")
            self.assertEqual(tv_cast["action"], "play")
            self.assertEqual(tv_cast["title"], "Vacation_4K.mp4")

            # 4) Phone notification mirroring propagates to PC store and Android TV banner
            await phone.send_text(
                json.dumps(
                    {
                        "type": "notification_mirror",
                        "device_id": "phone-01",
                        "timestamp": now_ms(),
                        "seq": 8,
                        "notification_id": "0|com.whatsapp|101",
                        "package_name": "com.whatsapp",
                        "app_name": "WhatsApp",
                        "title": "Sam",
                        "body": "Movie starts in 5 minutes!",
                        "category": "msg",
                        "dismissed": False,
                    }
                )
            )
            notif_ack = json.loads(await phone.recv_text() or "{}")
            self.assertEqual(notif_ack["ack_seq"], 8)
            tv_notif = json.loads(await asyncio.wait_for(tv.recv_text(), timeout=1.0) or "{}")
            self.assertEqual(tv_notif["type"], "notification_mirror")
            self.assertEqual(tv_notif["app_name"], "WhatsApp")
            self.assertIn("0|com.whatsapp|101", self.mock.active_notifications)

            # Dismiss notification and confirm removal propagates
            await phone.send_text(
                json.dumps(
                    {
                        "type": "notification_mirror",
                        "device_id": "phone-01",
                        "timestamp": now_ms(),
                        "seq": 9,
                        "notification_id": "0|com.whatsapp|101",
                        "package_name": "com.whatsapp",
                        "app_name": "WhatsApp",
                        "title": "",
                        "body": "",
                        "dismissed": True,
                    }
                )
            )
            dismiss_ack = json.loads(await phone.recv_text() or "{}")
            self.assertEqual(dismiss_ack["ack_seq"], 9)
            tv_dismiss = json.loads(await asyncio.wait_for(tv.recv_text(), timeout=1.0) or "{}")
            self.assertTrue(tv_dismiss["dismissed"])
            self.assertNotIn("0|com.whatsapp|101", self.mock.active_notifications)
        finally:
            await phone.close()
            await tv.close()

    async def test_04_input_latency_budget(self) -> None:
        stats = await run_benchmark("127.0.0.1", self.port, count=150)
        self.assertLess(stats["p95_ms"], 20.0, f"p95 latency exceeded budget: {stats}")


if __name__ == "__main__":
    suite = unittest.defaultTestLoader.loadTestsFromTestCase(EcosystemE2ETests)
    runner = unittest.TextTestRunner(verbosity=2)
    result = runner.run(suite)
    sys.exit(0 if result.wasSuccessful() else 1)
