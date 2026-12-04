#!/usr/bin/env python3
"""Real-binary End-to-End Security & Protocol Test against the compiled Rust PC Hub server.

Spawns the real Rust `headless_server` binary (exact production `network_listener`,
`pairing`, `secure_channel`, and `media_server` code) and verifies:
1. Browser `Origin` header is rejected with HTTP 403 on real Rust `:8900`.
2. Server Ed25519 mutual-auth handshake verifies against the server's real key + SHA-256 fingerprint.
3. Plaintext frames before `key_exchange` are rejected (`encryption_required`).
4. Real X25519 + HKDF-SHA256 + ChaCha20-Poly1305 AEAD interoperability between Python & Rust.
5. Encrypted unauthenticated `text_input` / `mouse_move` is rejected (`unauthenticated`).
6. Pairing with channel-bound Ed25519 proof-of-possession + PIN issues a real `:8901` Bearer token.
7. Real Rust HTTP `:8901` rejects unauthenticated (401) & browser Origin (403), accepts valid Bearer
   token (200), uploads files, and never overwrites colliding filenames (`hello.txt` -> `hello (1).txt`).
8. Reconnecting with zero PIN via Ed25519 `auth_response` over a fresh AEAD channel succeeds.
"""

from __future__ import annotations

import asyncio
import base64
import hashlib
import http.client
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path

from ed25519_pure import Ed25519Keypair
from secure_channel_py import SecureChannelPy, verify_server_handshake, x25519_keygen
from ws_proto import WebSocketConnection, connect_ws

ROOT = Path(__file__).resolve().parent.parent.parent
DEFAULT_BIN = ROOT / "pc-client" / "src-tauri" / "target" / "debug" / "headless_server"


def now_ms() -> int:
    return int(time.time() * 1000)


async def _establish_encrypted(
    conn: WebSocketConnection,
    client_id: str,
    expected_fp: str,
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
    assert verify_server_handshake(
        challenge["device_id"], srv_pub_b64, srv_nonce, srv_eph, challenge["server_signature"]
    ), "Server mutual-auth Ed25519 signature failed!"

    cli_priv, cli_pub = x25519_keygen()
    cli_nonce = os.urandom(32)
    await conn.send_text(
        json.dumps(
            {
                "type": "key_exchange",
                "device_id": client_id,
                "timestamp": now_ms(),
                "ephemeral_pubkey": base64.b64encode(cli_pub).decode("ascii"),
                "client_nonce": base64.b64encode(cli_nonce).decode("ascii"),
            }
        )
    )
    ch = SecureChannelPy.derive(
        is_server=False,
        my_x25519_priv=cli_priv,
        my_x25519_pub=cli_pub,
        peer_x25519_pub=srv_eph,
        server_id=challenge["device_id"],
        server_ed25519_pub=srv_pub,
        server_nonce=srv_nonce,
        client_nonce=cli_nonce,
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

    async def test_real_rust_pc_server_end_to_end(self) -> None:
        ws_port = self.meta["ws_port"]
        http_port = self.meta["http_port"]
        pin = self.meta["pin"]
        fp = self.meta["fingerprint"]

        # 1) Browser Origin rejected with 403 by real Rust server
        with self.assertRaises(ConnectionError) as ctx:
            await connect_ws("127.0.0.1", ws_port, origin="https://evil.example")
        self.assertIn("403", str(ctx.exception))

        # 2) Plaintext command before key_exchange rejected with encryption_required
        plain = await connect_ws("127.0.0.1", ws_port)
        try:
            await plain.recv_text()
            await plain.recv_text()
            await plain.send_text(
                json.dumps(
                    {
                        "type": "mouse_move",
                        "device_id": "rogue",
                        "timestamp": now_ms(),
                        "seq": 1,
                        "dx": 5,
                        "dy": 5,
                    }
                )
            )
            ack = json.loads(await plain.recv_text() or "{}")
            self.assertEqual(ack["status"], "error")
            self.assertEqual(ack["error"], "encryption_required")
        finally:
            await plain.close()

        # 3) Encrypted channel + mutual auth + unauth rejection + pairing + HTTP :8901 checks
        kp = Ed25519Keypair()
        conn = await connect_ws("127.0.0.1", ws_port)
        try:
            ch, _ = await _establish_encrypted(conn, "real-phone-1", fp)

            # Unauthenticated command over encrypted channel still rejected!
            await _send_enc(
                conn,
                ch,
                {
                    "type": "text_input",
                    "device_id": "real-phone-1",
                    "timestamp": now_ms(),
                    "seq": 10,
                    "text": "evil",
                },
            )
            unauth_ack = await _recv_enc(conn, ch)
            self.assertEqual(unauth_ack["status"], "error")
            self.assertEqual(unauth_ack["error"], "unauthenticated")

            # Pair legitimately with channel_binding signature + PIN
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
            token = pair_resp["session_token"]
            self.assertEqual(len(token), 64)

            # Authenticated mouse_move succeeds!
            await _send_enc(
                conn,
                ch,
                {
                    "type": "mouse_move",
                    "device_id": "real-phone-1",
                    "timestamp": now_ms(),
                    "seq": 11,
                    "dx": 3.5,
                    "dy": -1.5,
                },
            )
            ok_ack = await _recv_enc(conn, ch)
            self.assertEqual(ok_ack["status"], "ok")
            self.assertEqual(ok_ack["ack_seq"], 11)

            # 4) Verify real Rust HTTP :8901 server auth, Origin block & no-overwrite
            hc = http.client.HTTPConnection("127.0.0.1", http_port, timeout=3)
            hc.request("GET", "/files")
            r_unauth = hc.getresponse()
            r_unauth.read()
            self.assertEqual(r_unauth.status, 401)

            hc.request(
                "GET",
                "/files",
                headers={"Authorization": f"Bearer {token}", "Origin": "https://evil.example"},
            )
            r_origin = hc.getresponse()
            r_origin.read()
            self.assertEqual(r_origin.status, 403)

            hc.request(
                "POST",
                "/upload?name=hello.txt&target=pc",
                body=b"v1-data",
                headers={"Authorization": f"Bearer {token}"},
            )
            r_up1 = hc.getresponse()
            j1 = json.loads(r_up1.read().decode())
            self.assertEqual(r_up1.status, 200)
            self.assertEqual(j1["filename"], "hello.txt")

            hc.request(
                "POST",
                "/upload?name=hello.txt&target=pc",
                body=b"v2-data",
                headers={"Authorization": f"Bearer {token}"},
            )
            r_up2 = hc.getresponse()
            j2 = json.loads(r_up2.read().decode())
            self.assertEqual(r_up2.status, 200)
            self.assertEqual(j2["filename"], "hello (1).txt")
            hc.close()
        finally:
            await conn.close()

        # 5) Reconnect with zero PIN via Ed25519 auth_response over a brand-new AEAD channel
        conn2 = await connect_ws("127.0.0.1", ws_port)
        try:
            ch2, _ = await _establish_encrypted(conn2, "real-phone-1", fp)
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
            self.assertEqual(auth_res["type"], "auth_result")
            self.assertTrue(auth_res["authenticated"])
            self.assertIn("session_token", auth_res)
        finally:
            await conn2.close()


if __name__ == "__main__":
    suite = unittest.defaultTestLoader.loadTestsFromTestCase(RealRustServerE2ETests)
    runner = unittest.TextTestRunner(verbosity=2)
    result = runner.run(suite)
    sys.exit(0 if result.wasSuccessful() else 1)
