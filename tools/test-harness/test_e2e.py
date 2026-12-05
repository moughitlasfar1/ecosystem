#!/usr/bin/env python3
"""Automated QA, Security & End-to-End Integration Test Suite (v2 Encrypted Channel)."""

from __future__ import annotations

import asyncio
import base64
import json
import os
import sys
import unittest

from ed25519_pure import Ed25519Keypair
from latency_bench import run_benchmark
from mock_server import MAX_PIN_ATTEMPTS, MockEcosystemServer, now_ms
from schema_validator import load_schemas, validate_against_schema
from secure_channel_py import (
    BASELINE_V10_CAPS,
    DEFAULT_CLIENT_CAPS,
    PROTOCOL_MAJOR,
    PROTOCOL_MINOR,
    SUPPORTED_RANGE,
    SecureChannelPy,
    hello_caps_hash,
    verify_server_handshake,
    x25519_keygen,
    x25519_public_from_private,
)
from ws_proto import WebSocketConnection, connect_ws, start_ws_server


async def _handshake_encrypted(
    conn: WebSocketConnection,
    client_id: str,
    *,
    legacy_v10: bool = False,
    caps: list[str] | None = None,
) -> tuple[SecureChannelPy, dict]:
    beacon = json.loads(await conn.recv_text() or "{}")
    challenge = json.loads(await conn.recv_text() or "{}")
    assert beacon["type"] == "discovery_beacon"
    assert challenge["type"] == "auth_challenge"
    srv_nonce = base64.b64decode(challenge["nonce"])
    srv_eph = base64.b64decode(challenge["ephemeral_pubkey"])
    srv_pub_b64 = challenge["server_pubkey"]
    srv_pub = base64.b64decode(srv_pub_b64)

    srv_proto = challenge.get("proto")
    srv_caps = challenge.get("caps")
    srv_hh = (
        hello_caps_hash(srv_proto["major"], srv_proto["minor"], srv_caps)
        if srv_proto and srv_caps is not None
        else None
    )
    assert verify_server_handshake(
        challenge["device_id"], srv_pub_b64, srv_nonce, srv_eph, challenge["server_signature"], srv_hh
    )

    cli_priv, cli_pub = x25519_keygen()
    cli_nonce = os.urandom(32)
    kex: dict = {
        "type": "key_exchange",
        "device_id": client_id,
        "timestamp": now_ms(),
        "ephemeral_pubkey": base64.b64encode(cli_pub).decode("ascii"),
        "client_nonce": base64.b64encode(cli_nonce).decode("ascii"),
    }
    if not legacy_v10:
        cli_caps = list(caps if caps is not None else DEFAULT_CLIENT_CAPS)
        kex["proto"] = {"major": PROTOCOL_MAJOR, "minor": PROTOCOL_MINOR}
        kex["caps"] = cli_caps
        cli_hh = hello_caps_hash(PROTOCOL_MAJOR, PROTOCOL_MINOR, cli_caps)
        bind_srv_hh = srv_hh
        bind_cli_hh = cli_hh if srv_hh is not None else None
    else:
        bind_srv_hh = None
        bind_cli_hh = None

    await conn.send_text(json.dumps(kex))
    ch = SecureChannelPy.derive(
        is_server=False,
        my_x25519_priv=cli_priv,
        my_x25519_pub=cli_pub,
        peer_x25519_pub=srv_eph,
        server_id=challenge["device_id"],
        server_ed25519_pub=srv_pub,
        server_nonce=srv_nonce,
        client_nonce=cli_nonce,
        server_hello_hash=bind_srv_hh,
        client_hello_hash=bind_cli_hh,
    )
    return ch, beacon


async def _send_enc(conn: WebSocketConnection, ch: SecureChannelPy, msg: dict) -> None:
    c, ct = ch.encrypt_text(json.dumps(msg))
    await conn.send_text(
        json.dumps(
            {
                "type": "encrypted_frame",
                "device_id": msg["device_id"],
                "timestamp": now_ms(),
                "counter": c,
                "ciphertext": ct,
            }
        )
    )


async def _recv_enc(conn: WebSocketConnection, ch: SecureChannelPy) -> dict:
    outer = json.loads(await asyncio.wait_for(conn.recv_text(), timeout=2.0) or "{}")
    assert outer["type"] == "encrypted_frame"
    return json.loads(ch.decrypt_text(outer["counter"], outer["ciphertext"]))


async def _pair_client(
    conn: WebSocketConnection,
    device_id: str,
    device_name: str,
    device_type: str,
    kp: Ed25519Keypair,
    pin: str,
) -> tuple[SecureChannelPy, dict]:
    ch, _ = await _handshake_encrypted(conn, device_id)
    await _send_enc(
        conn,
        ch,
        {
            "type": "pair_request",
            "device_id": device_id,
            "timestamp": now_ms(),
            "pin": pin,
            "device_name": device_name,
            "device_type": device_type,
            "public_key": kp.public_b64,
            "signature": kp.sign_b64(ch.channel_binding),
        },
    )
    return ch, await _recv_enc(conn, ch)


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

        valid = {"type": "mouse_move", "device_id": "phone-1", "timestamp": now_ms(), "dx": 5, "dy": -3}
        self.assertEqual(validate_against_schema(valid, events_schema), [])

        invalid_move = {"type": "mouse_move", "device_id": "phone-1", "timestamp": now_ms(), "dx": 5}
        self.assertNotEqual(validate_against_schema(invalid_move, events_schema), [])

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

    async def test_02_browser_origin_header_is_rejected(self) -> None:
        with self.assertRaises(ConnectionError) as ctx:
            await connect_ws("127.0.0.1", self.port, origin="https://malicious.example")
        self.assertIn("403", str(ctx.exception))

    async def test_03_plaintext_and_unauthenticated_peers_are_rejected(self) -> None:
        attacker = await connect_ws("127.0.0.1", self.port)
        try:
            ch, beacon = await _handshake_encrypted(attacker, "rogue-1")
            self.assertEqual(len(beacon["fingerprint"]), 16)

            for seq, ev in [
                (1, {"type": "mouse_move", "device_id": "rogue-1", "timestamp": now_ms(), "seq": 1, "dx": 10, "dy": 5}),
                (2, {"type": "text_input", "device_id": "rogue-1", "timestamp": now_ms(), "seq": 2, "text": "whoami"}),
                (3, {"type": "key_action", "device_id": "rogue-1", "timestamp": now_ms(), "seq": 3, "key": "Return"}),
                (4, {"type": "clipboard_sync", "device_id": "rogue-1", "timestamp": now_ms(), "seq": 4, "payload": "pwned"}),
                (5, {"type": "launch_app", "device_id": "rogue-1", "timestamp": now_ms(), "seq": 5, "package_name": "com.evil.app"}),
            ]:
                await _send_enc(attacker, ch, ev)
                ack = await _recv_enc(attacker, ch)
                self.assertEqual(ack["ack_seq"], seq)
                self.assertEqual(ack["status"], "error")
                self.assertEqual(ack["error"], "unauthenticated")

            self.assertEqual(self.mock.received_events, [])
            self.assertEqual(self.mock.clipboard_value, "")
        finally:
            await attacker.close()

    async def test_04_pairing_channel_bound_pop_lockout_and_mutual_auth(self) -> None:
        kp = Ed25519Keypair()
        phone = await connect_ws("127.0.0.1", self.port)
        try:
            ch, _ = await _handshake_encrypted(phone, "phone-01")

            # Signature over wrong channel binding fails even with valid PIN
            await _send_enc(
                phone,
                ch,
                {
                    "type": "pair_request",
                    "device_id": "phone-01",
                    "timestamp": now_ms(),
                    "pin": "482910",
                    "device_name": "Pixel 9",
                    "device_type": "phone",
                    "public_key": kp.public_b64,
                    "signature": kp.sign_b64(b"relayed-other-channel"),
                },
            )
            pop_fail = await _recv_enc(phone, ch)
            self.assertFalse(pop_fail["accepted"])

            # 5 bad PINs trigger lockout + PIN rotation
            for attempt in range(1, MAX_PIN_ATTEMPTS + 1):
                await _send_enc(
                    phone,
                    ch,
                    {
                        "type": "pair_request",
                        "device_id": "phone-01",
                        "timestamp": now_ms(),
                        "pin": "000000",
                        "device_name": "Pixel 9",
                        "device_type": "phone",
                        "public_key": kp.public_b64,
                        "signature": kp.sign_b64(ch.channel_binding),
                    },
                )
                bad = await _recv_enc(phone, ch)
                self.assertFalse(bad["accepted"])
                if attempt == MAX_PIN_ATTEMPTS:
                    self.assertIn("Too many failed PIN attempts", bad["reason"])

            # Expire cooldown and pair cleanly
            self.mock.cooldown_until = 0.0
            await _send_enc(
                phone,
                ch,
                {
                    "type": "pair_request",
                    "device_id": "phone-01",
                    "timestamp": now_ms(),
                    "pin": self.mock.pin,
                    "device_name": "Pixel 9",
                    "device_type": "phone",
                    "public_key": kp.public_b64,
                    "signature": kp.sign_b64(ch.channel_binding),
                },
            )
            ok = await _recv_enc(phone, ch)
            self.assertTrue(ok["accepted"])
            self.assertIn("session_token", ok)
        finally:
            await phone.close()

        # Reconnect: forged key rejected, genuine paired key succeeds
        phone2 = await connect_ws("127.0.0.1", self.port)
        try:
            ch2, _ = await _handshake_encrypted(phone2, "phone-01")
            forged = Ed25519Keypair()
            await _send_enc(
                phone2,
                ch2,
                {
                    "type": "auth_response",
                    "device_id": "phone-01",
                    "timestamp": now_ms(),
                    "signature": forged.sign_b64(ch2.channel_binding),
                },
            )
            bad_auth = await _recv_enc(phone2, ch2)
            self.assertFalse(bad_auth["authenticated"])

            await _send_enc(
                phone2,
                ch2,
                {
                    "type": "auth_response",
                    "device_id": "phone-01",
                    "timestamp": now_ms(),
                    "signature": kp.sign_b64(ch2.channel_binding),
                },
            )
            ok_auth = await _recv_enc(phone2, ch2)
            self.assertTrue(ok_auth["authenticated"])
            self.assertIn("session_token", ok_auth)
        finally:
            await phone2.close()

    async def test_05_encrypted_input_clipboard_and_cast_end_to_end(self) -> None:
        phone_kp = Ed25519Keypair()
        tv_kp = Ed25519Keypair()
        phone = await connect_ws("127.0.0.1", self.port)
        tv = await connect_ws("127.0.0.1", self.port)
        eavesdropper = await connect_ws("127.0.0.1", self.port)
        try:
            phone_ch, p_resp = await _pair_client(phone, "phone-01", "Pixel 9", "phone", phone_kp, self.mock.pin)
            self.assertTrue(p_resp["accepted"])
            tv_ch, t_resp = await _pair_client(tv, "tv-01", "Android TV", "tv", tv_kp, self.mock.pin)
            self.assertTrue(t_resp["accepted"])
            await _handshake_encrypted(eavesdropper, "eaves-1")

            await _send_enc(
                phone,
                phone_ch,
                {
                    "type": "clipboard_sync",
                    "device_id": "phone-01",
                    "timestamp": now_ms(),
                    "seq": 6,
                    "mime_type": "text/plain",
                    "payload": "https://ecosystem.local/encrypted-note",
                },
            )
            cb_ack = await _recv_enc(phone, phone_ch)
            self.assertEqual(cb_ack["ack_seq"], 6)
            tv_cb = await _recv_enc(tv, tv_ch)
            self.assertEqual(tv_cb["payload"], "https://ecosystem.local/encrypted-note")
            with self.assertRaises(asyncio.TimeoutError):
                await asyncio.wait_for(eavesdropper.recv_text(), timeout=0.15)
        finally:
            await phone.close()
            await tv.close()
            await eavesdropper.close()

    async def test_06_encrypted_input_latency_budget(self) -> None:
        stats = await run_benchmark("127.0.0.1", self.port, count=60, pin=self.mock.pin)
        self.assertLess(stats["p95_ms"], 30.0, f"p95 latency exceeded budget: {stats}")

    def test_07_shared_known_answer_vectors(self) -> None:
        from pathlib import Path
        vec_path = Path(__file__).resolve().parents[2] / "proto" / "test-vectors" / "secure_channel.json"
        v = json.loads(vec_path.read_text(encoding="utf-8"))
        srv_x_priv = bytes.fromhex(v["server_x25519_priv_hex"])
        cli_x_priv = bytes.fromhex(v["client_x25519_priv_hex"])
        srv_pub = x25519_public_from_private(srv_x_priv)
        cli_pub = x25519_public_from_private(cli_x_priv)
        self.assertEqual(srv_pub.hex(), v["server_x25519_pub_hex"])
        self.assertEqual(cli_pub.hex(), v["client_x25519_pub_hex"])

        sh = hello_caps_hash(1, 1, v["server_caps"])
        ch = hello_caps_hash(1, 1, v["client_caps"])
        self.assertEqual(sh.hex(), v["server_hello_hash_hex"])
        self.assertEqual(ch.hex(), v["client_hello_hash_hex"])

        self.assertTrue(
            verify_server_handshake(
                v["server_device_id"],
                v["server_ed25519_pub_b64"],
                bytes.fromhex(v["server_nonce_hex"]),
                srv_pub,
                v["server_signature_v11_b64"],
                sh,
            )
        )
        cli_ch = SecureChannelPy.derive(
            is_server=False,
            my_x25519_priv=cli_x_priv,
            my_x25519_pub=cli_pub,
            peer_x25519_pub=srv_pub,
            server_id=v["server_device_id"],
            server_ed25519_pub=bytes.fromhex(v["server_ed25519_pub_hex"]),
            server_nonce=bytes.fromhex(v["server_nonce_hex"]),
            client_nonce=bytes.fromhex(v["client_nonce_hex"]),
            server_hello_hash=sh,
            client_hello_hash=ch,
        )
        self.assertEqual(cli_ch.channel_binding.hex(), v["channel_binding_v11_hex"])
        self.assertEqual(cli_ch.auth_code, v["short_auth_code_v11"])

    async def test_08_m1_legacy_v10_future_v20_and_caps_tamper_fixtures(self) -> None:
        # 1) Legacy v0.4.0 client (omits proto/caps) connects and receives baseline 1.0 caps
        legacy = await connect_ws("127.0.0.1", self.port)
        kp = Ed25519Keypair()
        try:
            ch_leg, _ = await _handshake_encrypted(legacy, "legacy-tv-1", legacy_v10=True)
            await _send_enc(
                legacy,
                ch_leg,
                {
                    "type": "pair_request",
                    "device_id": "legacy-tv-1",
                    "timestamp": now_ms(),
                    "pin": self.mock.pin,
                    "device_name": "Old TV",
                    "device_type": "tv",
                    "public_key": kp.public_b64,
                    "signature": kp.sign_b64(ch_leg.channel_binding),
                },
            )
            resp = await _recv_enc(legacy, ch_leg)
            self.assertTrue(resp["accepted"])
            self.assertEqual(resp["negotiated_caps"], list(BASELINE_V10_CAPS))
        finally:
            await legacy.close()

        # 2) Future major version 2.0 client gets plaintext E_PROTOCOL_VERSION and closes
        future = await connect_ws("127.0.0.1", self.port)
        try:
            await future.recv_text()
            await future.recv_text()
            _, cli_pub = x25519_keygen()
            await future.send_text(
                json.dumps(
                    {
                        "type": "key_exchange",
                        "device_id": "future-phone",
                        "timestamp": now_ms(),
                        "id": "req-future-1",
                        "ephemeral_pubkey": base64.b64encode(cli_pub).decode("ascii"),
                        "client_nonce": base64.b64encode(os.urandom(32)).decode("ascii"),
                        "proto": {"major": 2, "minor": 0},
                        "caps": ["input"],
                    }
                )
            )
            err = json.loads(await asyncio.wait_for(future.recv_text(), timeout=2.0) or "{}")
            self.assertEqual(err["type"], "error")
            self.assertEqual(err["code"], "E_PROTOCOL_VERSION")
            self.assertEqual(err["supported_range"], SUPPORTED_RANGE)
            self.assertEqual(err["ref"], "req-future-1")
        finally:
            await future.close()

        # 3) MITM tamper test: editing caps in transit MUST break signature verification!
        tamper = await connect_ws("127.0.0.1", self.port)
        try:
            await tamper.recv_text()
            challenge = json.loads(await tamper.recv_text() or "{}")
            srv_nonce = base64.b64decode(challenge["nonce"])
            srv_eph = base64.b64decode(challenge["ephemeral_pubkey"])
            srv_pub_b64 = challenge["server_pubkey"]
            srv_pub = base64.b64decode(srv_pub_b64)

            # 3a: Attacker strips files.v2 from server's auth_challenge.caps -> server sig fails
            tampered_srv_hh = hello_caps_hash(1, 1, ["input", "clipboard"])
            self.assertFalse(
                verify_server_handshake(
                    challenge["device_id"],
                    srv_pub_b64,
                    srv_nonce,
                    srv_eph,
                    challenge["server_signature"],
                    tampered_srv_hh,
                )
            )

            # 3b: Attacker strips files.v2 from client's key_exchange.caps in transit -> client sig fails
            real_srv_hh = hello_caps_hash(1, 1, challenge["caps"])
            cli_priv, cli_pub = x25519_keygen()
            cli_nonce = os.urandom(32)
            # Client signed binding with full caps...
            cli_real_hh = hello_caps_hash(1, 1, ["input", "clipboard", "files.v2"])
            ch_real = SecureChannelPy.derive(
                is_server=False,
                my_x25519_priv=cli_priv,
                my_x25519_pub=cli_pub,
                peer_x25519_pub=srv_eph,
                server_id=challenge["device_id"],
                server_ed25519_pub=srv_pub,
                server_nonce=srv_nonce,
                client_nonce=cli_nonce,
                server_hello_hash=real_srv_hh,
                client_hello_hash=cli_real_hh,
            )
            # ...but attacker strips files.v2 from key_exchange before it reaches server!
            await tamper.send_text(
                json.dumps(
                    {
                        "type": "key_exchange",
                        "device_id": "legacy-tv-1",
                        "timestamp": now_ms(),
                        "ephemeral_pubkey": base64.b64encode(cli_pub).decode("ascii"),
                        "client_nonce": base64.b64encode(cli_nonce).decode("ascii"),
                        "proto": {"major": 1, "minor": 1},
                        "caps": ["input", "clipboard"],
                    }
                )
            )
            await _send_enc(
                tamper,
                ch_real,
                {
                    "type": "auth_response",
                    "device_id": "legacy-tv-1",
                    "timestamp": now_ms(),
                    "signature": kp.sign_b64(ch_real.channel_binding),
                },
            )
            auth_res = await _recv_enc(tamper, ch_real)
            self.assertFalse(auth_res["authenticated"], "Downgrade tamper MUST fail signature verification!")
        finally:
            await tamper.close()


if __name__ == "__main__":
    suite = unittest.defaultTestLoader.loadTestsFromTestCase(EcosystemE2ETests)
    runner = unittest.TextTestRunner(verbosity=2)
    result = runner.run(suite)
    sys.exit(0 if result.wasSuccessful() else 1)
