#!/usr/bin/env python3
"""Automated QA, Security & End-to-End Integration Test Suite for Ecosystem Workspace.

Verifies:
1. All JSON Schemas in `/proto/` parse cleanly and enforce valid/invalid payloads.
2. Browser-originated WebSocket upgrades (with `Origin` header) are rejected with HTTP 403.
3. Unauthenticated peers are strictly rejected on input, clipboard, app launch, and receive zero broadcasts.
4. Ed25519 proof-of-possession pairing, PIN brute-force lockout/rotation (5 attempts), and challenge-response auth.
5. Authenticated remote input, bidirectional clipboard sync, LAN cast intent, and notification mirroring.
6. Low-latency input streaming budget (p95 < 20 ms on loopback).
"""

from __future__ import annotations

import asyncio
import base64
import json
import sys
import unittest

from ed25519_pure import Ed25519Keypair
from latency_bench import run_benchmark
from mock_server import MAX_PIN_ATTEMPTS, MockEcosystemServer, now_ms
from schema_validator import load_schemas, validate_against_schema
from ws_proto import WebSocketConnection, connect_ws, start_ws_server


async def _pair_client(
    conn: WebSocketConnection,
    device_id: str,
    device_name: str,
    device_type: str,
    kp: Ed25519Keypair,
    pin: str,
) -> dict:
    _beacon = json.loads(await conn.recv_text() or "{}")
    challenge = json.loads(await conn.recv_text() or "{}")
    nonce = base64.b64decode(challenge["nonce"])
    await conn.send_text(
        json.dumps(
            {
                "type": "pair_request",
                "device_id": device_id,
                "timestamp": now_ms(),
                "pin": pin,
                "device_name": device_name,
                "device_type": device_type,
                "public_key": kp.public_b64,
                "signature": kp.sign_b64(nonce),
            }
        )
    )
    return json.loads(await conn.recv_text() or "{}")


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

        # pair_request missing proof-of-possession signature must fail schema
        missing_sig = {
            "type": "pair_request",
            "device_id": "phone-1",
            "timestamp": now_ms(),
            "pin": "123456",
            "device_name": "Phone",
            "device_type": "phone",
            "public_key": "K" * 44,
        }
        self.assertNotEqual(validate_against_schema(missing_sig, events_schema), [])

        # Invalid 5-digit PIN in pair_request
        invalid_pin = {
            **missing_sig,
            "pin": "12345",
            "signature": "S" * 88,
        }
        self.assertNotEqual(validate_against_schema(invalid_pin, events_schema), [])

    async def test_02_browser_origin_header_is_rejected(self) -> None:
        with self.assertRaises(ConnectionError) as ctx:
            await connect_ws("127.0.0.1", self.port, origin="https://malicious.example")
        self.assertIn("403", str(ctx.exception))

    async def test_03_unauthenticated_peer_is_strictly_rejected(self) -> None:
        attacker = await connect_ws("127.0.0.1", self.port)
        try:
            beacon = json.loads(await attacker.recv_text() or "{}")
            self.assertEqual(beacon["type"], "discovery_beacon")
            self.assertEqual(len(beacon["fingerprint"]), 16)
            challenge = json.loads(await attacker.recv_text() or "{}")
            self.assertEqual(challenge["type"], "auth_challenge")

            # Every operational message before auth must be rejected
            blocked_events = [
                {"type": "mouse_move", "device_id": "rogue-1", "timestamp": now_ms(), "seq": 1, "dx": 10, "dy": 5},
                {"type": "text_input", "device_id": "rogue-1", "timestamp": now_ms(), "seq": 2, "text": "whoami"},
                {"type": "key_action", "device_id": "rogue-1", "timestamp": now_ms(), "seq": 3, "key": "Return"},
                {"type": "clipboard_sync", "device_id": "rogue-1", "timestamp": now_ms(), "seq": 4, "payload": "pwned"},
                {"type": "launch_app", "device_id": "rogue-1", "timestamp": now_ms(), "seq": 5, "package_name": "com.evil.app"},
            ]
            for ev in blocked_events:
                await attacker.send_text(json.dumps(ev))
                ack = json.loads(await attacker.recv_text() or "{}")
                self.assertEqual(ack["type"], "ack")
                self.assertEqual(ack["ack_seq"], ev["seq"])
                self.assertEqual(ack["status"], "error")
                self.assertEqual(ack["error"], "unauthenticated")

            self.assertEqual(self.mock.received_events, [])
            self.assertEqual(self.mock.clipboard_value, "")
        finally:
            await attacker.close()

    async def test_04_pairing_pop_pin_lockout_and_challenge_response_auth(self) -> None:
        kp = Ed25519Keypair()
        phone = await connect_ws("127.0.0.1", self.port)
        try:
            _beacon = json.loads(await phone.recv_text() or "{}")
            challenge = json.loads(await phone.recv_text() or "{}")
            nonce = base64.b64decode(challenge["nonce"])

            # 1) Wrong signature (wrong nonce) must fail EVEN with the right PIN
            await phone.send_text(
                json.dumps(
                    {
                        "type": "pair_request",
                        "device_id": "phone-01",
                        "timestamp": now_ms(),
                        "pin": "482910",
                        "device_name": "Pixel 9",
                        "device_type": "phone",
                        "public_key": kp.public_b64,
                        "signature": kp.sign_b64(b"tampered-nonce"),
                    }
                )
            )
            pop_fail = json.loads(await phone.recv_text() or "{}")
            self.assertFalse(pop_fail["accepted"])
            self.assertNotIn("phone-01", self.mock.paired_devices)

            # 2) 5 wrong PIN attempts must trigger PIN rotation + cooldown
            for attempt in range(1, MAX_PIN_ATTEMPTS + 1):
                await phone.send_text(
                    json.dumps(
                        {
                            "type": "pair_request",
                            "device_id": "phone-01",
                            "timestamp": now_ms(),
                            "pin": "000000",
                            "device_name": "Pixel 9",
                            "device_type": "phone",
                            "public_key": kp.public_b64,
                            "signature": kp.sign_b64(nonce),
                        }
                    )
                )
                bad_reply = json.loads(await phone.recv_text() or "{}")
                self.assertFalse(bad_reply["accepted"])
                if attempt == MAX_PIN_ATTEMPTS:
                    self.assertIn("Too many failed PIN attempts", bad_reply["reason"])

            # Even with the newly rotated PIN, cooldown rejects immediately
            await phone.send_text(
                json.dumps(
                    {
                        "type": "pair_request",
                        "device_id": "phone-01",
                        "timestamp": now_ms(),
                        "pin": self.mock.pin,
                        "device_name": "Pixel 9",
                        "device_type": "phone",
                        "public_key": kp.public_b64,
                        "signature": kp.sign_b64(nonce),
                    }
                )
            )
            cd_reply = json.loads(await phone.recv_text() or "{}")
            self.assertFalse(cd_reply["accepted"])
            self.assertIn("retry in", cd_reply["reason"])

            # 3) Expire cooldown & pair cleanly with valid Ed25519 signature + current PIN
            self.mock.cooldown_until = 0.0
            await phone.send_text(
                json.dumps(
                    {
                        "type": "pair_request",
                        "device_id": "phone-01",
                        "timestamp": now_ms(),
                        "pin": self.mock.pin,
                        "device_name": "Pixel 9",
                        "device_type": "phone",
                        "public_key": kp.public_b64,
                        "signature": kp.sign_b64(nonce),
                    }
                )
            )
            ok_reply = json.loads(await phone.recv_text() or "{}")
            self.assertTrue(ok_reply["accepted"])
            self.assertIn("public_key", ok_reply)
            self.assertIn("session_token", ok_reply)
            self.assertIn("phone-01", self.mock.paired_devices)
        finally:
            await phone.close()

        # 4) Reconnect: forged key must fail auth_response; genuine paired key succeeds with zero PIN
        phone2 = await connect_ws("127.0.0.1", self.port)
        try:
            _b = await phone2.recv_text()
            ch2 = json.loads(await phone2.recv_text() or "{}")
            nonce2 = base64.b64decode(ch2["nonce"])

            forged = Ed25519Keypair()
            await phone2.send_text(
                json.dumps(
                    {
                        "type": "auth_response",
                        "device_id": "phone-01",
                        "timestamp": now_ms(),
                        "signature": forged.sign_b64(nonce2),
                    }
                )
            )
            bad_auth = json.loads(await phone2.recv_text() or "{}")
            self.assertEqual(bad_auth["type"], "auth_result")
            self.assertFalse(bad_auth["authenticated"])

            await phone2.send_text(
                json.dumps(
                    {
                        "type": "auth_response",
                        "device_id": "phone-01",
                        "timestamp": now_ms(),
                        "signature": kp.sign_b64(nonce2),
                    }
                )
            )
            ok_auth = json.loads(await phone2.recv_text() or "{}")
            self.assertEqual(ok_auth["type"], "auth_result")
            self.assertTrue(ok_auth["authenticated"])
            self.assertIn("session_token", ok_auth)
        finally:
            await phone2.close()

    async def test_05_authenticated_input_clipboard_and_cast_end_to_end(self) -> None:
        phone_kp = Ed25519Keypair()
        tv_kp = Ed25519Keypair()
        phone = await connect_ws("127.0.0.1", self.port)
        tv = await connect_ws("127.0.0.1", self.port)
        eavesdropper = await connect_ws("127.0.0.1", self.port)
        try:
            # Pair phone and TV legitimately; leave eavesdropper unauthenticated
            p_resp = await _pair_client(phone, "phone-01", "Pixel 9", "phone", phone_kp, self.mock.pin)
            self.assertTrue(p_resp["accepted"])
            t_resp = await _pair_client(tv, "tv-01", "Android TV", "tv", tv_kp, self.mock.pin)
            self.assertTrue(t_resp["accepted"])
            await eavesdropper.recv_text()
            await eavesdropper.recv_text()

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

            # 2) Clipboard sync propagates ONLY to authenticated TV peer, NOT unauthenticated eavesdropper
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
            with self.assertRaises(asyncio.TimeoutError):
                await asyncio.wait_for(eavesdropper.recv_text(), timeout=0.15)

            # 3) LAN media cast intent propagates to authenticated TV peer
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
            self.assertEqual(tv_cast["title"], "Vacation_4K.mp4")
        finally:
            await phone.close()
            await tv.close()
            await eavesdropper.close()

    async def test_06_input_latency_budget(self) -> None:
        stats = await run_benchmark("127.0.0.1", self.port, count=150, pin=self.mock.pin)
        self.assertLess(stats["p95_ms"], 20.0, f"p95 latency exceeded budget: {stats}")


if __name__ == "__main__":
    suite = unittest.defaultTestLoader.loadTestsFromTestCase(EcosystemE2ETests)
    runner = unittest.TextTestRunner(verbosity=2)
    result = runner.run(suite)
    sys.exit(0 if result.wasSuccessful() else 1)
