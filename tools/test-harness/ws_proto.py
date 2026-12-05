"""Zero-dependency RFC 6455 asyncio WebSocket server and client.

Allows the Ecosystem QA & test harness to run inside any Python 3 environment
without external pip installs, while remaining 100% wire-compatible with
Rust `tokio-tungstenite` and Flutter `web_socket_channel`.
"""

from __future__ import annotations

import asyncio
import base64
import hashlib
import os
import struct
from typing import Awaitable, Callable

WS_MAGIC_GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"

OP_CONT = 0x0
OP_TEXT = 0x1
OP_BINARY = 0x2
OP_CLOSE = 0x8
OP_PING = 0x9
OP_PONG = 0xA


def _accept_key(sec_ws_key: str) -> str:
    digest = hashlib.sha1((sec_ws_key.strip() + WS_MAGIC_GUID).encode("ascii")).digest()
    return base64.b64encode(digest).decode("ascii")


def _apply_mask(data: bytes, mask: bytes) -> bytes:
    return bytes(b ^ mask[i & 3] for i, b in enumerate(data))


class WebSocketConnection:
    def __init__(
        self,
        reader: asyncio.StreamReader,
        writer: asyncio.StreamWriter,
        *,
        is_client: bool,
    ) -> None:
        self.reader = reader
        self.writer = writer
        self.is_client = is_client
        self.closed = False
        self.peername = writer.get_extra_info("peername")

    async def send_text(self, text: str) -> None:
        await self._send_frame(OP_TEXT, text.encode("utf-8"))

    async def send_binary(self, data: bytes) -> None:
        await self._send_frame(OP_BINARY, data)

    async def send_pong(self, payload: bytes = b"") -> None:
        await self._send_frame(OP_PONG, payload)

    async def close(self) -> None:
        if self.closed:
            return
        self.closed = True
        try:
            await self._send_frame(OP_CLOSE, b"")
        except Exception:
            pass
        try:
            self.writer.close()
            await self.writer.wait_closed()
        except Exception:
            pass

    async def _send_frame(self, opcode: int, payload: bytes) -> None:
        header = bytearray()
        header.append(0x80 | (opcode & 0x0F))
        length = len(payload)
        mask_bit = 0x80 if self.is_client else 0x00

        if length < 126:
            header.append(mask_bit | length)
        elif length < 65536:
            header.append(mask_bit | 126)
            header.extend(struct.pack("!H", length))
        else:
            header.append(mask_bit | 127)
            header.extend(struct.pack("!Q", length))

        if self.is_client:
            mask = os.urandom(4)
            header.extend(mask)
            body = _apply_mask(payload, mask)
        else:
            body = payload

        self.writer.write(bytes(header) + body)
        await self.writer.drain()

    async def recv_text(self) -> str | None:
        while not self.closed:
            try:
                head = await self.reader.readexactly(2)
            except (asyncio.IncompleteReadError, ConnectionError):
                self.closed = True
                return None

            b1, b2 = head[0], head[1]
            opcode = b1 & 0x0F
            masked = (b2 & 0x80) != 0
            length = b2 & 0x7F

            if length == 126:
                length = struct.unpack("!H", await self.reader.readexactly(2))[0]
            elif length == 127:
                length = struct.unpack("!Q", await self.reader.readexactly(8))[0]

            mask = await self.reader.readexactly(4) if masked else b""
            payload = await self.reader.readexactly(length) if length else b""
            if masked:
                payload = _apply_mask(payload, mask)

            if opcode == OP_TEXT:
                return payload.decode("utf-8")
            if opcode == OP_PING:
                await self.send_pong(payload)
                continue
            if opcode == OP_PONG:
                continue
            if opcode == OP_CLOSE:
                self.closed = True
                return None
        return None


async def connect_ws(
    host: str,
    port: int,
    path: str = "/",
    *,
    origin: str | None = None,
) -> WebSocketConnection:
    reader, writer = await asyncio.open_connection(host, port)
    key = base64.b64encode(os.urandom(16)).decode("ascii")
    origin_hdr = f"Origin: {origin}\r\n" if origin else ""
    request = (
        f"GET {path} HTTP/1.1\r\n"
        f"Host: {host}:{port}\r\n"
        f"Upgrade: websocket\r\n"
        f"Connection: Upgrade\r\n"
        f"{origin_hdr}"
        f"Sec-WebSocket-Key: {key}\r\n"
        f"Sec-WebSocket-Version: 13\r\n\r\n"
    )
    writer.write(request.encode("ascii"))
    await writer.drain()

    status_line = (await reader.readline()).decode("ascii", errors="replace").strip()
    if "101" not in status_line:
        writer.close()
        raise ConnectionError(f"WebSocket handshake rejected: {status_line}")

    headers: dict[str, str] = {}
    while True:
        line = (await reader.readline()).decode("ascii", errors="replace")
        if line in ("\r\n", "\n", ""):
            break
        if ":" in line:
            k, v = line.split(":", 1)
            headers[k.strip().lower()] = v.strip()

    expected = _accept_key(key)
    if headers.get("sec-websocket-accept") != expected:
        writer.close()
        raise ConnectionError("Invalid Sec-WebSocket-Accept header")

    return WebSocketConnection(reader, writer, is_client=True)


async def start_ws_server(
    host: str,
    port: int,
    handler: Callable[[WebSocketConnection], Awaitable[None]],
) -> asyncio.AbstractServer:
    async def _on_client(reader: asyncio.StreamReader, writer: asyncio.StreamWriter) -> None:
        try:
            req_line = await reader.readline()
            if not req_line:
                writer.close()
                return
            headers: dict[str, str] = {}
            while True:
                line = (await reader.readline()).decode("ascii", errors="replace")
                if line in ("\r\n", "\n", ""):
                    break
                if ":" in line:
                    k, v = line.split(":", 1)
                    headers[k.strip().lower()] = v.strip()

            if "origin" in headers:
                writer.write(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
                await writer.drain()
                writer.close()
                return

            sec_key = headers.get("sec-websocket-key")
            if not sec_key:
                writer.write(b"HTTP/1.1 400 Bad Request\r\n\r\n")
                await writer.drain()
                writer.close()
                return

            accept = _accept_key(sec_key)
            response = (
                "HTTP/1.1 101 Switching Protocols\r\n"
                "Upgrade: websocket\r\n"
                "Connection: Upgrade\r\n"
                f"Sec-WebSocket-Accept: {accept}\r\n\r\n"
            )
            writer.write(response.encode("ascii"))
            await writer.drain()

            conn = WebSocketConnection(reader, writer, is_client=False)
            await handler(conn)
        finally:
            try:
                writer.close()
            except Exception:
                pass

    return await asyncio.start_server(_on_client, host, port)
