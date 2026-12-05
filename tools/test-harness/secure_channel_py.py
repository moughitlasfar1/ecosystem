"""Zero-dependency pure-Python RFC 7748 X25519 + RFC 5869 HKDF-SHA256 + RFC 8439 ChaCha20-Poly1305.

Matches `pc-client/src-tauri/src/secure_channel.rs`, `Ed25519Auth.kt`, and `secure_channel.dart`
byte-for-byte, including v0.5.0 protocol/capability transcript binding, raw `seal_bytes`/`open_bytes`,
and the 6-digit Short Authentication Code (SAC).
"""

from __future__ import annotations

import base64
import hashlib
import hmac
import json
import os
import struct
from typing import Iterable

from ed25519_pure import verify_ed25519

PROTOCOL_MAJOR = 1
PROTOCOL_MINOR = 1
SUPPORTED_RANGE = "1.0..1.1"
BASELINE_V10_CAPS: tuple[str, ...] = ("cast", "clipboard", "input")
DEFAULT_PC_CAPS: tuple[str, ...] = (
    "cast",
    "clipboard",
    "files.v2",
    "input",
    "notifications",
    "tv_adb",
)
DEFAULT_CLIENT_CAPS: tuple[str, ...] = (
    "cast",
    "clipboard",
    "files.v2",
    "input",
    "notifications",
)

_P25519 = (1 << 255) - 19
_A24 = 121665


# --- Protocol Version & Capability Negotiation ---

def canonical_hello_json(major: int, minor: int, caps: Iterable[str]) -> str:
    sorted_caps = sorted(set(caps))
    return json.dumps(
        {"caps": sorted_caps, "proto": {"major": int(major), "minor": int(minor)}},
        separators=(",", ":"),
        ensure_ascii=False,
    )


def hello_caps_hash(major: int, minor: int, caps: Iterable[str]) -> bytes:
    return hashlib.sha256(canonical_hello_json(major, minor, caps).encode("utf-8")).digest()


def intersect_caps(local_caps: Iterable[str], remote_caps: Iterable[str]) -> list[str]:
    return sorted(set(local_caps) & set(remote_caps))


def short_auth_code(channel_binding: bytes) -> str:
    if len(channel_binding) < 4:
        raise ValueError("channel_binding must be at least 4 bytes")
    val = int.from_bytes(channel_binding[:4], "big") % 1_000_000
    return f"{val:06d}"


# --- RFC 7748 X25519 ---

def _x25519_clamp(scalar: bytes) -> int:
    s = bytearray(scalar)
    s[0] &= 248
    s[31] &= 127
    s[31] |= 64
    return int.from_bytes(s, "little")


def x25519(scalar: bytes, u_bytes: bytes) -> bytes:
    if len(scalar) != 32 or len(u_bytes) != 32:
        raise ValueError("X25519 inputs must be 32 bytes")
    k = _x25519_clamp(scalar)
    u_arr = bytearray(u_bytes)
    u_arr[31] &= 127
    u = int.from_bytes(u_arr, "little") % _P25519

    x_1 = u
    x_2, z_2 = 1, 0
    x_3, z_3 = u, 1
    swap = 0

    for t in range(254, -1, -1):
        k_t = (k >> t) & 1
        swap ^= k_t
        if swap:
            x_2, x_3 = x_3, x_2
            z_2, z_3 = z_3, z_2
        swap = k_t

        a = (x_2 + z_2) % _P25519
        aa = (a * a) % _P25519
        b = (x_2 - z_2) % _P25519
        bb = (b * b) % _P25519
        e = (aa - bb) % _P25519
        c = (x_3 + z_3) % _P25519
        d = (x_3 - z_3) % _P25519
        da = (d * a) % _P25519
        cb = (c * b) % _P25519
        x_3 = pow((da + cb) % _P25519, 2, _P25519)
        z_3 = (x_1 * pow((da - cb) % _P25519, 2, _P25519)) % _P25519
        x_2 = (aa * bb) % _P25519
        z_2 = (e * (aa + _A24 * e)) % _P25519

    if swap:
        x_2, x_3 = x_3, x_2
        z_2, z_3 = z_3, z_2

    res = (x_2 * pow(z_2, _P25519 - 2, _P25519)) % _P25519
    return res.to_bytes(32, "little")


def x25519_public_from_private(priv: bytes) -> bytes:
    base = (9).to_bytes(32, "little")
    return x25519(priv, base)


def x25519_keygen() -> tuple[bytes, bytes]:
    priv = os.urandom(32)
    return priv, x25519_public_from_private(priv)


# --- RFC 5869 HKDF-SHA256 ---

def hkdf_sha256(ikm: bytes, salt: bytes, info: bytes, length: int = 32) -> bytes:
    prk = hmac.new(salt, ikm, hashlib.sha256).digest()
    okm = bytearray()
    t = b""
    counter = 1
    while len(okm) < length:
        t = hmac.new(prk, t + info + bytes([counter]), hashlib.sha256).digest()
        okm.extend(t)
        counter += 1
    return bytes(okm[:length])


# --- RFC 8439 ChaCha20-Poly1305 ---

def _rotl32(v: int, c: int) -> int:
    return ((v << c) & 0xFFFFFFFF) | (v >> (32 - c))


def _qround(st: list[int], a: int, b: int, c: int, d: int) -> None:
    st[a] = (st[a] + st[b]) & 0xFFFFFFFF; st[d] = _rotl32(st[d] ^ st[a], 16)
    st[c] = (st[c] + st[d]) & 0xFFFFFFFF; st[b] = _rotl32(st[b] ^ st[c], 12)
    st[a] = (st[a] + st[b]) & 0xFFFFFFFF; st[d] = _rotl32(st[d] ^ st[a], 8)
    st[c] = (st[c] + st[d]) & 0xFFFFFFFF; st[b] = _rotl32(st[b] ^ st[c], 7)


def _chacha20_block(key: bytes, counter: int, nonce: bytes) -> bytes:
    const = (0x61707865, 0x3320646E, 0x79622D32, 0x6B206574)
    k = struct.unpack("<8I", key)
    n = struct.unpack("<3I", nonce)
    state = list(const) + list(k) + [counter & 0xFFFFFFFF] + list(n)
    working = list(state)
    for _ in range(10):
        _qround(working, 0, 4, 8, 12)
        _qround(working, 1, 5, 9, 13)
        _qround(working, 2, 6, 10, 14)
        _qround(working, 3, 7, 11, 15)
        _qround(working, 0, 5, 10, 15)
        _qround(working, 1, 6, 11, 12)
        _qround(working, 2, 7, 8, 13)
        _qround(working, 3, 4, 9, 14)
    out = [(working[i] + state[i]) & 0xFFFFFFFF for i in range(16)]
    return struct.pack("<16I", *out)


def _chacha20_xor(key: bytes, counter: int, nonce: bytes, data: bytes) -> bytes:
    out = bytearray(len(data))
    blk = counter
    for off in range(0, len(data), 64):
        ks = _chacha20_block(key, blk, nonce)
        chunk = data[off : off + 64]
        for i, b in enumerate(chunk):
            out[off + i] = b ^ ks[i]
        blk += 1
    return bytes(out)


def _poly1305_mac(otk: bytes, msg: bytes) -> bytes:
    r = int.from_bytes(otk[:16], "little") & 0x0FFFFFFC0FFFFFFC0FFFFFFC0FFFFFFF
    s = int.from_bytes(otk[16:32], "little")
    p = (1 << 130) - 5
    acc = 0
    for off in range(0, len(msg), 16):
        block = msg[off : off + 16]
        n = int.from_bytes(block + b"\x01", "little")
        acc = ((acc + n) * r) % p
    return ((acc + s) % (1 << 128)).to_bytes(16, "little")


def _pad16(data: bytes) -> bytes:
    rem = len(data) % 16
    return b"" if rem == 0 else b"\x00" * (16 - rem)


def chacha20_poly1305_encrypt(key: bytes, nonce: bytes, plaintext: bytes, aad: bytes) -> bytes:
    otk = _chacha20_block(key, 0, nonce)[:32]
    ct = _chacha20_xor(key, 1, nonce, plaintext)
    mac_data = aad + _pad16(aad) + ct + _pad16(ct) + struct.pack("<QQ", len(aad), len(ct))
    tag = _poly1305_mac(otk, mac_data)
    return ct + tag


def chacha20_poly1305_decrypt(key: bytes, nonce: bytes, ct_and_tag: bytes, aad: bytes) -> bytes:
    if len(ct_and_tag) < 16:
        raise ValueError("Ciphertext too short")
    ct, tag = ct_and_tag[:-16], ct_and_tag[-16:]
    otk = _chacha20_block(key, 0, nonce)[:32]
    mac_data = aad + _pad16(aad) + ct + _pad16(ct) + struct.pack("<QQ", len(aad), len(ct))
    expected_tag = _poly1305_mac(otk, mac_data)
    if not hmac.compare_digest(tag, expected_tag):
        raise ValueError("AEAD authentication tag verification failed")
    return _chacha20_xor(key, 1, nonce, ct)


# --- Ecosystem v2 / v1.1 Protocol Binding ---

def server_handshake_transcript(
    server_id: str,
    server_nonce: bytes,
    server_eph_pub: bytes,
    server_hello_hash: bytes | None = None,
) -> bytes:
    base = b"ecosystem-v2-srv|" + server_id.encode("utf-8") + b"|" + server_nonce + server_eph_pub
    if server_hello_hash is not None:
        return base + server_hello_hash
    return base


def compute_channel_binding(
    server_id: str,
    server_ed25519_pub: bytes,
    server_nonce: bytes,
    client_nonce: bytes,
    server_x25519_pub: bytes,
    client_x25519_pub: bytes,
    server_hello_hash: bytes | None = None,
    client_hello_hash: bytes | None = None,
) -> bytes:
    h = hashlib.sha256()
    h.update(b"ecosystem-v2-bind|")
    h.update(server_id.encode("utf-8"))
    h.update(b"|")
    h.update(server_ed25519_pub)
    h.update(server_nonce)
    h.update(client_nonce)
    h.update(server_x25519_pub)
    h.update(client_x25519_pub)
    if server_hello_hash is not None and client_hello_hash is not None:
        h.update(server_hello_hash)
        h.update(client_hello_hash)
    return h.digest()


def verify_server_handshake(
    server_id: str,
    server_pub_b64: str,
    server_nonce: bytes,
    server_eph_pub: bytes,
    server_sig_b64: str,
    server_hello_hash: bytes | None = None,
) -> bool:
    transcript = server_handshake_transcript(
        server_id, server_nonce, server_eph_pub, server_hello_hash
    )
    return verify_ed25519(server_pub_b64, transcript, server_sig_b64)


class SecureChannelPy:
    def __init__(self, send_key: bytes, recv_key: bytes, channel_binding: bytes) -> None:
        self._send_key = send_key
        self._recv_key = recv_key
        self.channel_binding = channel_binding
        self._send_counter = 0
        self._recv_counter = 0

    @property
    def auth_code(self) -> str:
        return short_auth_code(self.channel_binding)

    @classmethod
    def derive(
        cls,
        *,
        is_server: bool,
        my_x25519_priv: bytes,
        my_x25519_pub: bytes,
        peer_x25519_pub: bytes,
        server_id: str,
        server_ed25519_pub: bytes,
        server_nonce: bytes,
        client_nonce: bytes,
        server_hello_hash: bytes | None = None,
        client_hello_hash: bytes | None = None,
    ) -> "SecureChannelPy":
        shared = x25519(my_x25519_priv, peer_x25519_pub)
        if all(b == 0 for b in shared):
            raise ValueError("Rejected low-order X25519 key")
        srv_pub = my_x25519_pub if is_server else peer_x25519_pub
        cli_pub = peer_x25519_pub if is_server else my_x25519_pub
        salt = server_nonce + client_nonce
        c2s_key = hkdf_sha256(shared, salt, b"ecosystem-v2-c2s|" + srv_pub + cli_pub, 32)
        s2c_key = hkdf_sha256(shared, salt, b"ecosystem-v2-s2c|" + srv_pub + cli_pub, 32)
        send_key, recv_key = (s2c_key, c2s_key) if is_server else (c2s_key, s2c_key)
        binding = compute_channel_binding(
            server_id,
            server_ed25519_pub,
            server_nonce,
            client_nonce,
            srv_pub,
            cli_pub,
            server_hello_hash,
            client_hello_hash,
        )
        return cls(send_key, recv_key, binding)

    @staticmethod
    def _nonce(counter: int) -> bytes:
        return b"\x00\x00\x00\x00" + struct.pack("<Q", counter)

    @staticmethod
    def _aad(counter: int) -> bytes:
        return b"ecosystem-v2-frame|" + struct.pack("<Q", counter)

    def seal_bytes(self, plaintext: bytes) -> tuple[int, bytes]:
        c = self._send_counter
        self._send_counter += 1
        ct = chacha20_poly1305_encrypt(self._send_key, self._nonce(c), plaintext, self._aad(c))
        return c, ct

    def open_bytes(self, counter: int, ciphertext: bytes) -> bytes:
        if counter != self._recv_counter:
            raise ValueError(f"AEAD counter mismatch (expected {self._recv_counter}, got {counter})")
        pt = chacha20_poly1305_decrypt(self._recv_key, self._nonce(counter), ciphertext, self._aad(counter))
        self._recv_counter += 1
        return pt

    def encrypt_text(self, plaintext: str) -> tuple[int, str]:
        c, ct = self.seal_bytes(plaintext.encode("utf-8"))
        return c, base64.b64encode(ct).decode("ascii")

    def decrypt_text(self, counter: int, ciphertext_b64: str) -> str:
        raw = base64.b64decode(ciphertext_b64)
        return self.open_bytes(counter, raw).decode("utf-8")
