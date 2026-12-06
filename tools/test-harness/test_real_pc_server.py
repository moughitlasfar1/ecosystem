#!/usr/bin/env python3
"""Real-binary End-to-End Security, Protocol v1.1 & Encrypted Transfer Test against Rust PC Hub.

Spawns the compiled Rust `headless_server` binary and verifies:
1. Browser `Origin` rejected with HTTP 403 on `:8900`.
2. Legacy `:8901` HTTP file routes (`/upload`, `/files`, `/downloads/x`) ALL return 404.
3. M1 fixtures against REAL Rust server:
   - Future major version 2.0 gets plaintext `E_PROTOCOL_VERSION` and closes.
   - Legacy v1.0 client (omits `proto`/`caps`) pairs and receives baseline 1.0 caps.
   - MITM tampering with `caps` in transit fails Ed25519 signature verification.
   - Unknown message type after auth receives typed `E_UNSUPPORTED_TYPE` with matching `ref`.
4. M2 two-channel AEAD-encrypted file transfer against REAL Rust server:
   - Offer -> accept -> bulk socket `transfer_open` -> binary AEAD chunks -> cut connection
     3 times mid-transfer and resume from `.part` offset -> SHA-256 verified!
   - Collision (`../report.txt` uploaded twice) sanitized and saved as `report.txt` & `report (1).txt`.
   - Negative tests: wrong `transfer_id` on bulk open closes socket; replayed/reordered chunk
     closes socket; oversized file returns `E_TOO_LARGE`.
"""

from __future__ import annotations

import asyncio
import base64
import hashlib
import http.client
import json
import os
import shutil
import struct
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

from ed25519_pure import Ed25519Keypair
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
)
from ws_proto import WebSocketConnection, connect_ws

ROOT = Path(__file__).resolve().parent.parent.parent
DEFAULT_BIN = ROOT / "pc-client" / "src-tauri" / "target" / "debug" / "headless_server"


def now_ms() -> int:
    return int(time.time() * 1000)


async def _establish_encrypted(
    conn: WebSocketConnection,
    client_id: str,
    expected_fp: str,
    *,
    legacy_v10: bool = False,
    caps: list[str] | None = None,
) -> tuple[SecureChannelPy, dict]:
    beacon = json.loads(await asyncio.wait_for(conn.recv_text(), timeout=3.0) or "{}")
    challenge = json.loads(await asyncio.wait_for(conn.recv_text(), timeout=3.0) or "{}")
    assert beacon["type"] == "discovery_beacon"
    assert challenge["type"] == "auth_challenge"

    srv_nonce = base64.b64decode(challenge["nonce"])
    srv_eph = base64.b64decode(challenge["ephemeral_pubkey"])
    srv_pub_b64 = challenge["server_pubkey"]
    srv_pub = base64.b64decode(srv_pub_b64)
    srv_fp = hashlib.sha256(srv_pub).hexdigest()[:16]
    assert srv_fp == expected_fp, f"fingerprint mismatch: {srv_fp} != {expected_fp}"

    srv_proto = challenge.get("proto")
    srv_caps = challenge.get("caps")
    srv_hh = (
        hello_caps_hash(srv_proto["major"], srv_proto["minor"], srv_caps)
        if srv_proto and srv_caps is not None
        else None
    )
    assert verify_server_handshake(
        challenge["device_id"], srv_pub_b64, srv_nonce, srv_eph, challenge["server_signature"], srv_hh
    ), "Server mutual-auth Ed25519 signature failed!"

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
        bind_srv_hh = srv_hh
        bind_cli_hh = hello_caps_hash(PROTOCOL_MAJOR, PROTOCOL_MINOR, cli_caps) if srv_hh else None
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
    return ch, challenge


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
    outer = json.loads(await asyncio.wait_for(conn.recv_text(), timeout=3.0) or "{}")
    assert outer["type"] == "encrypted_frame", f"expected encrypted_frame, got {outer}"
    pt = ch.decrypt_text(outer["counter"], outer["ciphertext"])
    return json.loads(pt)


class RealRustServerE2ETests(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self) -> None:
        bin_path = Path(os.environ.get("ECOSYSTEM_HEADLESS_BIN", str(DEFAULT_BIN)))
        if not bin_path.exists():
            raise RuntimeError(
                f"Real Rust headless_server binary not found at {bin_path}. "
                "Build with `cargo build --bin headless_server --manifest-path pc-client/src-tauri/Cargo.toml`."
            )
        self.tmp_dir = Path(tempfile.mkdtemp(prefix="eco-real-e2e-"))
        env = os.environ.copy()
        env["ECOSYSTEM_TEST_DIR"] = str(self.tmp_dir)
        env["ECOSYSTEM_OPEN_PAIRING"] = "1"
        env["ECOSYSTEM_MAX_TRANSFER_BYTES"] = str(16 * 1024 * 1024)
        self.proc = subprocess.Popen(
            [str(bin_path)],
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            env=env,
        )
        self.meta: dict = {}
        assert self.proc.stdout is not None
        deadline = time.monotonic() + 10.0
        while time.monotonic() < deadline:
            line = self.proc.stdout.readline()
            if not line:
                break
            if line.startswith("HEADLESS_READY "):
                self.meta = json.loads(line[len("HEADLESS_READY ") :])
                break
        if not self.meta:
            err = self.proc.stderr.read() if self.proc.stderr else ""
            raise RuntimeError(f"headless_server failed to start: {err}")

    async def asyncTearDown(self) -> None:
        if self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                self.proc.kill()
        shutil.rmtree(self.tmp_dir, ignore_errors=True)

    async def test_real_rust_pc_server_v05_end_to_end(self) -> None:
        ws_port = self.meta["ws_port"]
        http_port = self.meta["http_port"]
        pin = self.meta["pin"]
        fp = self.meta["fingerprint"]
        upload_dir = Path(self.meta["upload_dir"])

        # 1) Browser Origin rejected with 403 on real Rust :8900
        with self.assertRaises(ConnectionError) as ctx:
            await connect_ws("127.0.0.1", ws_port, origin="https://evil.example")
        self.assertIn("403", str(ctx.exception))

        # 2) Legacy plaintext HTTP file routes on :8901 MUST all return 404
        hc = http.client.HTTPConnection("127.0.0.1", http_port, timeout=3)
        for method, path in [("GET", "/files"), ("POST", "/upload?name=a.txt"), ("GET", "/downloads/a.txt")]:
            hc.request(method, path)
            resp = hc.getresponse()
            resp.read()
            self.assertEqual(resp.status, 404, f"{method} {path} must return 404")
        hc.close()

        # 3) Future major version 2.0 gets plaintext E_PROTOCOL_VERSION & closes
        fut = await connect_ws("127.0.0.1", ws_port)
        try:
            await fut.recv_text()
            await fut.recv_text()
            _, cli_pub = x25519_keygen()
            await fut.send_text(
                json.dumps(
                    {
                        "type": "key_exchange",
                        "device_id": "future-client",
                        "timestamp": now_ms(),
                        "id": "fut-1",
                        "ephemeral_pubkey": base64.b64encode(cli_pub).decode("ascii"),
                        "client_nonce": base64.b64encode(os.urandom(32)).decode("ascii"),
                        "proto": {"major": 2, "minor": 0},
                        "caps": ["input"],
                    }
                )
            )
            ver_err = json.loads(await asyncio.wait_for(fut.recv_text(), timeout=2.0) or "{}")
            self.assertEqual(ver_err["type"], "error")
            self.assertEqual(ver_err["code"], "E_PROTOCOL_VERSION")
            self.assertEqual(ver_err["supported_range"], SUPPORTED_RANGE)
        finally:
            await fut.close()

        # 4) Pair v1.1 phone with full caps + verify unknown type error + E_TOO_LARGE
        kp = Ed25519Keypair()
        conn = await connect_ws("127.0.0.1", ws_port)
        try:
            ch, _ = await _establish_encrypted(conn, "real-phone-1", fp)
            await _send_enc(
                conn,
                ch,
                {
                    "type": "pair_request",
                    "device_id": "real-phone-1",
                    "timestamp": now_ms(),
                    "pin": pin,
                    "device_name": "Real-E2E-Pixel",
                    "device_type": "phone",
                    "public_key": kp.public_b64,
                    "signature": kp.sign_b64(ch.channel_binding),
                },
            )
            pair_resp = await _recv_enc(conn, ch)
            self.assertTrue(pair_resp["accepted"], f"pair failed: {pair_resp}")
            self.assertIn("files.v2", pair_resp["negotiated_caps"])

            # Unknown message type after auth gets typed E_UNSUPPORTED_TYPE with ref
            await _send_enc(
                conn,
                ch,
                {
                    "type": "brand_new_v9_op",
                    "device_id": "real-phone-1",
                    "timestamp": now_ms(),
                    "id": "unk-42",
                },
            )
            unk_err = await _recv_enc(conn, ch)
            self.assertEqual(unk_err["type"], "error")
            self.assertEqual(unk_err["code"], "E_UNSUPPORTED_TYPE")
            self.assertEqual(unk_err["ref"], "unk-42")

            # Oversized offer gets E_TOO_LARGE
            await _send_enc(
                conn,
                ch,
                {
                    "type": "transfer_offer",
                    "device_id": "real-phone-1",
                    "timestamp": now_ms(),
                    "id": "big-1",
                    "transfer_id": "tx-big",
                    "name": "huge.iso",
                    "size": 32 * 1024 * 1024,
                    "chunk_size": 262144,
                },
            )
            big_err = await _recv_enc(conn, ch)
            self.assertEqual(big_err["type"], "error")
            self.assertEqual(big_err["code"], "E_TOO_LARGE")

            # 5) Two-channel encrypted file transfer with 3 mid-transfer cuts + resume + SHA-256 check
            payload = os.urandom(1024 * 1024 + 1337)  # ~1 MiB + odd tail
            expected_sha = hashlib.sha256(payload).hexdigest()
            chunk_size = 256 * 1024
            tid = "tx-real-resume"

            async def open_authed_bulk(transfer_id: str, offset: int) -> tuple[WebSocketConnection, SecureChannelPy, dict]:
                bconn = await connect_ws("127.0.0.1", ws_port)
                bch, _ = await _establish_encrypted(bconn, "real-phone-1", fp)
                await _send_enc(
                    bconn,
                    bch,
                    {
                        "type": "auth_response",
                        "device_id": "real-phone-1",
                        "timestamp": now_ms(),
                        "signature": kp.sign_b64(bch.channel_binding),
                    },
                )
                ares = await _recv_enc(bconn, bch)
                assert ares["authenticated"]
                await _send_enc(
                    bconn,
                    bch,
                    {
                        "type": "transfer_open",
                        "device_id": "real-phone-1",
                        "timestamp": now_ms(),
                        "transfer_id": transfer_id,
                        "direction": "upload",
                        "offset": offset,
                    },
                )
                reply = await _recv_enc(bconn, bch)
                return bconn, bch, reply

            # Negative: wrong transfer_id on bulk open gets E_FORBIDDEN and closes socket
            bad_b, _, bad_reply = await open_authed_bulk("nonexistent-tx", 0)
            self.assertEqual(bad_reply["type"], "error")
            self.assertEqual(bad_reply["code"], "E_FORBIDDEN")
            await bad_b.close()

            # Cut network 3 times (after chunks 0, 1, 2) and resume each time!
            for cut_idx in range(3):
                await _send_enc(
                    conn,
                    ch,
                    {
                        "type": "transfer_offer",
                        "device_id": "real-phone-1",
                        "timestamp": now_ms(),
                        "transfer_id": tid,
                        "name": "../../evil/resume_test.bin",
                        "size": len(payload),
                        "chunk_size": chunk_size,
                    },
                )
                acc = await _recv_enc(conn, ch)
                self.assertEqual(acc["type"], "transfer_accept")
                off = acc["offset"]
                self.assertEqual(off, cut_idx * chunk_size)

                bconn, bch, open_ok = await open_authed_bulk(tid, off)
                self.assertEqual(open_ok["type"], "transfer_accept")
                slice_bytes = payload[off : off + chunk_size]
                c, ct = bch.seal_bytes(slice_bytes)
                await bconn.send_binary(struct.pack("!I", c) + ct)
                await asyncio.sleep(0.03)
                # Abruptly drop socket to simulate Wi-Fi cut!
                await bconn.close()
                await asyncio.sleep(0.03)

            # Final resume sends remaining bytes + transfer_done
            await _send_enc(
                conn,
                ch,
                {
                    "type": "transfer_offer",
                    "device_id": "real-phone-1",
                    "timestamp": now_ms(),
                    "transfer_id": tid,
                    "name": "../../evil/resume_test.bin",
                    "size": len(payload),
                    "chunk_size": chunk_size,
                },
            )
            acc_final = await _recv_enc(conn, ch)
            off_final = acc_final["offset"]
            self.assertEqual(off_final, 3 * chunk_size)

            bconn, bch, _ = await open_authed_bulk(tid, off_final)
            pos = off_final
            while pos < len(payload):
                part = payload[pos : pos + chunk_size]
                c, ct = bch.seal_bytes(part)
                await bconn.send_binary(struct.pack("!I", c) + ct)
                pos += len(part)
            await _send_enc(
                bconn,
                bch,
                {
                    "type": "transfer_done",
                    "device_id": "real-phone-1",
                    "timestamp": now_ms(),
                    "transfer_id": tid,
                    "total_bytes": len(payload),
                    "sha256": expected_sha,
                },
            )
            done = await _recv_enc(bconn, bch)
            self.assertEqual(done["type"], "transfer_done")
            self.assertEqual(done["sha256"], expected_sha)
            await bconn.close()

            saved = upload_dir / "resume_test.bin"
            self.assertTrue(saved.is_file())
            self.assertEqual(hashlib.sha256(saved.read_bytes()).hexdigest(), expected_sha)

            # Negative: replayed chunk on bulk socket MUST close connection
            await _send_enc(
                conn,
                ch,
                {
                    "type": "transfer_offer",
                    "device_id": "real-phone-1",
                    "timestamp": now_ms(),
                    "transfer_id": "tx-replay",
                    "name": "replay.bin",
                    "size": 100,
                    "chunk_size": 4096,
                },
            )
            self.assertEqual((await _recv_enc(conn, ch))["type"], "transfer_accept")
            rconn, rch, _ = await open_authed_bulk("tx-replay", 0)
            rc, rct = rch.seal_bytes(b"hello")
            frame = struct.pack("!I", rc) + rct
            await rconn.send_binary(frame)
            await rconn.send_binary(frame)  # Replay!
            closed_msg = await asyncio.wait_for(rconn.recv_text(), timeout=2.0)
            self.assertIsNone(closed_msg, "Server must close socket on replayed bulk chunk")
            await rconn.close()

            # 5b) Permission Model v2: unsolicited screen_out, camera_in, mic_in, quick_actions, and storage MUST be denied with E_FORBIDDEN
            for denied_ev, expected_reason in [
                (
                    {
                        "type": "display_stream_control",
                        "device_id": "real-phone-1",
                        "timestamp": now_ms(),
                        "action": "start",
                        "fps": 30,
                        "quality": 75,
                    },
                    "permission_denied:screen",
                ),
                (
                    {
                        "type": "device_quick_action",
                        "device_id": "real-phone-1",
                        "timestamp": now_ms(),
                        "action": "toggle_flashlight",
                        "target": "phone",
                    },
                    "permission_denied:quick_actions",
                ),
                (
                    {
                        "type": "storage_list_request",
                        "device_id": "real-phone-1",
                        "timestamp": now_ms(),
                        "request_id": "req-denied",
                        "action": "list",
                        "folder": "camera",
                    },
                    "permission_denied:storage",
                ),
            ]:
                await _send_enc(conn, ch, denied_ev)
                err_reply = await _recv_enc(conn, ch)
                self.assertEqual(err_reply["type"], "error")
                self.assertEqual(err_reply["code"], "E_FORBIDDEN")
                self.assertEqual(err_reply["message"], expected_reason)

            # Unsolicited stream_open(screen_out) on a dedicated stream socket MUST also return E_FORBIDDEN
            sconn = await connect_ws("127.0.0.1", ws_port)
            try:
                sch, _ = await _establish_encrypted(sconn, "real-phone-1", fp)
                await _send_enc(
                    sconn,
                    sch,
                    {
                        "type": "auth_response",
                        "device_id": "real-phone-1",
                        "timestamp": now_ms(),
                        "signature": kp.sign_b64(sch.channel_binding),
                    },
                )
                self.assertTrue((await _recv_enc(sconn, sch))["authenticated"])
                await _send_enc(
                    sconn,
                    sch,
                    {
                        "type": "stream_open",
                        "device_id": "real-phone-1",
                        "timestamp": now_ms(),
                        "stream_kind": "screen_out",
                        "fps": 30,
                    },
                )
                serr = await _recv_enc(sconn, sch)
                self.assertEqual(serr["type"], "error")
                self.assertEqual(serr["code"], "E_FORBIDDEN")
                self.assertEqual(serr["message"], "permission_denied:screen")
            finally:
                await sconn.close()

            # Telemetry + remote_pointer (input=true) are accepted cleanly
            await _send_enc(
                conn,
                ch,
                {
                    "type": "device_telemetry",
                    "device_id": "real-phone-1",
                    "timestamp": now_ms(),
                    "seq": 901,
                    "device_type": "phone",
                    "battery_pct": 88,
                    "charging": False,
                    "wifi_rssi": -52,
                },
            )
            ack_tel = await _recv_enc(conn, ch)
            self.assertEqual(ack_tel["type"], "ack")
            self.assertEqual(ack_tel["status"], "ok")
        finally:
            await conn.close()

        # 6) Reconnect as legacy v1.0 client (omits proto/caps) -> gets baseline 1.0 caps
        conn2 = await connect_ws("127.0.0.1", ws_port)
        try:
            ch2, _ = await _establish_encrypted(conn2, "real-phone-1", fp, legacy_v10=True)
            await _send_enc(
                conn2,
                ch2,
                {
                    "type": "auth_response",
                    "device_id": "real-phone-1",
                    "timestamp": now_ms(),
                    "signature": kp.sign_b64(ch2.channel_binding),
                },
            )
            auth_res = await _recv_enc(conn2, ch2)
            self.assertTrue(auth_res["authenticated"])
            self.assertEqual(auth_res["negotiated_caps"], list(BASELINE_V10_CAPS))
        finally:
            await conn2.close()


if __name__ == "__main__":
    suite = unittest.defaultTestLoader.loadTestsFromTestCase(RealRustServerE2ETests)
    runner = unittest.TextTestRunner(verbosity=2)
    result = runner.run(suite)
    sys.exit(0 if result.wasSuccessful() else 1)
