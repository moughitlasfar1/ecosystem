#!/usr/bin/env python3
"""WebSocket input event latency benchmark (over ChaCha20-Poly1305 AEAD encrypted channel)."""

from __future__ import annotations

import argparse
import asyncio
import base64
import json
import os
import statistics
import time

from ed25519_pure import Ed25519Keypair
from mock_server import MockEcosystemServer, now_ms
from secure_channel_py import (
    DEFAULT_CLIENT_CAPS,
    PROTOCOL_MAJOR,
    PROTOCOL_MINOR,
    SecureChannelPy,
    hello_caps_hash,
    verify_server_handshake,
    x25519_keygen,
)
from ws_proto import connect_ws, start_ws_server


async def run_benchmark(
    host: str,
    port: int,
    count: int,
    *,
    pin: str = "123456",
) -> dict[str, float]:
    conn = await connect_ws(host, port)
    _beacon = json.loads(await asyncio.wait_for(conn.recv_text(), timeout=2.0) or "{}")
    challenge = json.loads(await asyncio.wait_for(conn.recv_text(), timeout=2.0) or "{}")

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
    if not verify_server_handshake(
        challenge["device_id"], srv_pub_b64, srv_nonce, srv_eph, challenge["server_signature"], srv_hh
    ):
        raise RuntimeError("Server handshake verification failed")

    cli_priv, cli_pub = x25519_keygen()
    cli_nonce = os.urandom(32)
    cli_caps = list(DEFAULT_CLIENT_CAPS)
    cli_hh = hello_caps_hash(PROTOCOL_MAJOR, PROTOCOL_MINOR, cli_caps) if srv_hh else None
    await conn.send_text(
        json.dumps(
            {
                "type": "key_exchange",
                "device_id": "bench-phone",
                "timestamp": now_ms(),
                "ephemeral_pubkey": base64.b64encode(cli_pub).decode("ascii"),
                "client_nonce": base64.b64encode(cli_nonce).decode("ascii"),
                "proto": {"major": PROTOCOL_MAJOR, "minor": PROTOCOL_MINOR},
                "caps": cli_caps,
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
        server_hello_hash=srv_hh,
        client_hello_hash=cli_hh,
    )

    kp = Ed25519Keypair()
    pair_msg = json.dumps(
        {
            "type": "pair_request",
            "device_id": "bench-phone",
            "timestamp": now_ms(),
            "pin": pin,
            "device_name": "Bench Phone",
            "device_type": "phone",
            "public_key": kp.public_b64,
            "signature": kp.sign_b64(ch.channel_binding),
        }
    )
    c, ct = ch.encrypt_text(pair_msg)
    await conn.send_text(
        json.dumps(
            {
                "type": "encrypted_frame",
                "device_id": "bench-phone",
                "timestamp": now_ms(),
                "counter": c,
                "ciphertext": ct,
            }
        )
    )
    outer_resp = json.loads(await asyncio.wait_for(conn.recv_text(), timeout=2.0) or "{}")
    pair_resp = json.loads(ch.decrypt_text(outer_resp["counter"], outer_resp["ciphertext"]))
    if not pair_resp.get("accepted"):
        await conn.close()
        raise RuntimeError(f"Benchmark authentication failed: {pair_resp}")

    latencies_ms: list[float] = []
    start_all = time.perf_counter()

    for seq in range(1, count + 1):
        inner = json.dumps(
            {
                "type": "mouse_move",
                "device_id": "bench-phone",
                "timestamp": now_ms(),
                "seq": seq,
                "dx": 2.5,
                "dy": -1.5,
            }
        )
        t0 = time.perf_counter()
        c, ct = ch.encrypt_text(inner)
        await conn.send_text(
            json.dumps(
                {
                    "type": "encrypted_frame",
                    "device_id": "bench-phone",
                    "timestamp": now_ms(),
                    "counter": c,
                    "ciphertext": ct,
                }
            )
        )
        while True:
            raw = await conn.recv_text()
            if raw is None:
                raise RuntimeError("Connection closed during benchmark")
            outer = json.loads(raw)
            msg = json.loads(ch.decrypt_text(outer["counter"], outer["ciphertext"]))
            if msg.get("type") == "ack" and msg.get("ack_seq") == seq:
                if msg.get("status") != "ok":
                    raise RuntimeError(f"Unexpected error ack: {msg}")
                latencies_ms.append((time.perf_counter() - t0) * 1000.0)
                break

    elapsed_s = time.perf_counter() - start_all
    await conn.close()

    latencies_ms.sort()

    def pct(p: float) -> float:
        idx = min(len(latencies_ms) - 1, int(round((p / 100.0) * (len(latencies_ms) - 1))))
        return latencies_ms[idx]

    return {
        "count": float(count),
        "throughput_eps": count / max(elapsed_s, 1e-6),
        "min_ms": latencies_ms[0],
        "avg_ms": statistics.fmean(latencies_ms),
        "p50_ms": pct(50),
        "p95_ms": pct(95),
        "p99_ms": pct(99),
        "max_ms": latencies_ms[-1],
    }


async def _main_async(host: str, port: int, count: int, pin: str, standalone: bool) -> None:
    server = None
    if standalone:
        mock = MockEcosystemServer(pin=pin, quiet=True)
        server = await start_ws_server(host, 0, mock.handle_client)
        port = server.sockets[0].getsockname()[1]

    try:
        stats = await run_benchmark(host, port, count, pin=pin)
        print(
            f"Encrypted Input Event Latency Benchmark ({int(stats['count'])} mouse_move packets):\n"
            f"  Throughput : {stats['throughput_eps']:.1f} events/sec\n"
            f"  p50 / p95  : {stats['p50_ms']:.3f} ms / {stats['p95_ms']:.3f} ms\n"
            f"  Max        : {stats['max_ms']:.3f} ms"
        )
    finally:
        if server is not None:
            server.close()
            await server.wait_closed()


def main() -> None:
    parser = argparse.ArgumentParser(description="Benchmark Ecosystem encrypted WebSocket input latency")
    parser.add_argument("--host", default=None)
    parser.add_argument("--port", type=int, default=None)
    parser.add_argument("--pin", default="123456")
    parser.add_argument("--count", type=int, default=100)
    parser.add_argument("--external", action="store_true")
    args = parser.parse_args()
    use_external = args.external or args.host is not None or args.port is not None
    host = args.host or "127.0.0.1"
    port = args.port or 8900
    asyncio.run(_main_async(host, port, args.count, args.pin, standalone=not use_external))


if __name__ == "__main__":
    main()
