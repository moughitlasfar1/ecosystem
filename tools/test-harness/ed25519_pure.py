"""Zero-dependency pure-Python RFC 8032 Ed25519 implementation for the QA test harness."""

from __future__ import annotations

import base64
import hashlib
import os

Q = 2**255 - 19
L = 2**252 + 27742317777372353535851937790883648493
D = (-121665 * pow(121666, Q - 2, Q)) % Q
I = pow(2, (Q - 1) // 4, Q)


def _sha512(data: bytes) -> bytes:
    return hashlib.sha512(data).digest()


def _xrecover(y: int) -> int:
    xx = (y * y - 1) * pow(D * y * y + 1, Q - 2, Q) % Q
    x = pow(xx, (Q + 3) // 8, Q)
    if (x * x - xx) % Q != 0:
        x = (x * I) % Q
    if x % 2 != 0:
        x = Q - x
    return x


_BY = (4 * pow(5, Q - 2, Q)) % Q
_BX = _xrecover(_BY)
BASE = (_BX % Q, _BY % Q, 1, (_BX * _BY) % Q)


def _point_add(p1: tuple[int, int, int, int], p2: tuple[int, int, int, int]) -> tuple[int, int, int, int]:
    x1, y1, z1, t1 = p1
    x2, y2, z2, t2 = p2
    a = ((y1 - x1) * (y2 - x2)) % Q
    b = ((y1 + x1) * (y2 + x2)) % Q
    c = (2 * D * t1 * t2) % Q
    d = (2 * z1 * z2) % Q
    e = (b - a) % Q
    f = (d - c) % Q
    g = (d + c) % Q
    h = (b + a) % Q
    return ((e * f) % Q, (g * h) % Q, (f * g) % Q, (e * h) % Q)


def _scalar_mul(p: tuple[int, int, int, int], e: int) -> tuple[int, int, int, int]:
    q = (0, 1, 1, 0)
    while e > 0:
        if e & 1:
            q = _point_add(q, p)
        p = _point_add(p, p)
        e >>= 1
    return q


def _encode_point(p: tuple[int, int, int, int]) -> bytes:
    x, y, z, _ = p
    zi = pow(z, Q - 2, Q)
    x = (x * zi) % Q
    y = (y * zi) % Q
    bits = y | ((x & 1) << 255)
    return bits.to_bytes(32, "little")


def _decode_point(raw: bytes) -> tuple[int, int, int, int]:
    if len(raw) != 32:
        raise ValueError("Invalid Ed25519 point length")
    y = int.from_bytes(raw, "little") & ((1 << 255) - 1)
    sign = (raw[31] >> 7) & 1
    if y >= Q:
        raise ValueError("Invalid Ed25519 point y >= Q")
    x = _xrecover(y)
    if (x & 1) != sign:
        x = (Q - x) % Q
    if (y * y - x * x - 1 - D * x * x * y * y) % Q != 0:
        raise ValueError("Point not on curve")
    return (x, y, 1, (x * y) % Q)


def _clamp_scalar(h: bytes) -> int:
    a = bytearray(h[:32])
    a[0] &= 248
    a[31] &= 127
    a[31] |= 64
    return int.from_bytes(a, "little")


class Ed25519Keypair:
    def __init__(self, seed: bytes | None = None) -> None:
        self.seed = seed if seed is not None else os.urandom(32)
        if len(self.seed) != 32:
            raise ValueError("Seed must be 32 bytes")
        h = _sha512(self.seed)
        self._scalar = _clamp_scalar(h)
        self._prefix = h[32:]
        self.public_bytes = _encode_point(_scalar_mul(BASE, self._scalar))

    @property
    def public_b64(self) -> str:
        return base64.b64encode(self.public_bytes).decode("ascii")

    @property
    def fingerprint(self) -> str:
        return hashlib.sha256(self.public_bytes).hexdigest()[:16]

    def sign(self, message: bytes) -> bytes:
        r = int.from_bytes(_sha512(self._prefix + message), "little") % L
        r_enc = _encode_point(_scalar_mul(BASE, r))
        k = int.from_bytes(_sha512(r_enc + self.public_bytes + message), "little") % L
        s = (r + k * self._scalar) % L
        return r_enc + s.to_bytes(32, "little")

    def sign_b64(self, message: bytes) -> str:
        return base64.b64encode(self.sign(message)).decode("ascii")


def verify_ed25519(public_key_b64: str, message: bytes, signature_b64: str) -> bool:
    try:
        pub = base64.b64decode(public_key_b64, validate=True)
        sig = base64.b64decode(signature_b64, validate=True)
        if len(pub) != 32 or len(sig) != 64:
            return False
        a_pt = _decode_point(pub)
        r_bytes = sig[:32]
        r_pt = _decode_point(r_bytes)
        s = int.from_bytes(sig[32:], "little")
        if s >= L:
            return False
        k = int.from_bytes(_sha512(r_bytes + pub + message), "little") % L
        lhs = _encode_point(_scalar_mul(BASE, s))
        rhs = _encode_point(_point_add(r_pt, _scalar_mul(a_pt, k)))
        return lhs == rhs
    except Exception:
        return False
