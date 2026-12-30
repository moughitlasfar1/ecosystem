package com.ecosystem.client

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.ByteArrayOutputStream
import java.io.File
import java.net.Socket
import java.nio.charset.StandardCharsets
import java.util.Base64

class WebDavStorageServerTest {
    @get:Rule
    val tempFolder = TemporaryFolder()

    private data class RawResponse(val status: Int, val headers: String, val body: String)

    private fun rawRequest(
        port: Int,
        method: String,
        path: String,
        auth: String? = null,
        extraHeaders: Map<String, String> = emptyMap(),
        body: ByteArray = ByteArray(0),
    ): RawResponse {
        Socket("127.0.0.1", port).use { sock ->
            sock.soTimeout = 5000
            val out = sock.getOutputStream()
            val sb = StringBuilder()
            sb.append("$method $path HTTP/1.1\r\n")
            sb.append("Host: 127.0.0.1:$port\r\n")
            if (auth != null) sb.append("Authorization: $auth\r\n")
            if (body.isNotEmpty() || method == "PUT") {
                sb.append("Content-Length: ${body.size}\r\n")
            }
            for ((k, v) in extraHeaders) sb.append("$k: $v\r\n")
            sb.append("\r\n")
            out.write(sb.toString().toByteArray(StandardCharsets.ISO_8859_1))
            if (body.isNotEmpty()) out.write(body)
            out.flush()

            val baos = ByteArrayOutputStream()
            val buf = ByteArray(4096)
            while (true) {
                val n = sock.getInputStream().read(buf)
                if (n <= 0) break
                baos.write(buf, 0, n)
            }
            val raw = baos.toString(StandardCharsets.UTF_8.name())
            val idx = raw.indexOf("\r\n\r\n")
            val headerPart = if (idx >= 0) raw.substring(0, idx) else raw
            val bodyPart = if (idx >= 0) raw.substring(idx + 4) else ""
            val statusLine = headerPart.lineSequence().firstOrNull() ?: ""
            val code = statusLine.split(" ").getOrNull(1)?.toIntOrNull() ?: 0
            return RawResponse(code, headerPart, bodyPart)
        }
    }

    private fun basicHeader(user: String, token: String): String {
        val raw = "$user:$token".toByteArray(StandardCharsets.UTF_8)
        return "Basic " + Base64.getEncoder().encodeToString(raw)
    }

    @Test
    fun auth_propfind_crud_range_and_traversal_protection() {
        val dl = tempFolder.newFolder("Download")
        val docs = tempFolder.newFolder("Documents")
        val outside = File(tempFolder.root, "secret.txt").apply { writeText("nope") }

        val server = WebDavStorageServer(linkedMapOf("Download" to dl, "Documents" to docs))
        val snap = server.start(bindPort = 0, allowedPeerIp = "127.0.0.1")
        try {
            assertTrue(snap.active)
            val port = snap.port
            val token = snap.token!!
            val auth = basicHeader(WebDavStorageServer.DEFAULT_USERNAME, token)

            // Missing / wrong auth rejected with 401
            assertEquals(401, rawRequest(port, "PROPFIND", "/").status)
            assertEquals(401, rawRequest(port, "GET", "/Download/a.txt", auth = basicHeader("ecosystem", "wrong")).status)

            // PROPFIND / lists virtual roots
            val pf = rawRequest(port, "PROPFIND", "/", auth = auth, extraHeaders = mapOf("Depth" to "1"))
            assertEquals(207, pf.status)
            assertTrue(pf.body.contains("Download"))
            assertTrue(pf.body.contains("Documents"))

            // PUT + GET + Range roundtrip
            val payload = "Hello Dolphin WebDAV!".toByteArray(StandardCharsets.UTF_8)
            assertEquals(201, rawRequest(port, "PUT", "/Download/hello.txt", auth = auth, body = payload).status)
            val get = rawRequest(port, "GET", "/Download/hello.txt", auth = auth)
            assertEquals(200, get.status)
            assertEquals("Hello Dolphin WebDAV!", get.body)

            val partial = rawRequest(
                port,
                "GET",
                "/Download/hello.txt",
                auth = auth,
                extraHeaders = mapOf("Range" to "bytes=6-12"),
            )
            assertEquals(206, partial.status)
            assertEquals("Dolphin", partial.body)

            // MKCOL + MOVE + DELETE
            assertEquals(201, rawRequest(port, "MKCOL", "/Documents/Sub", auth = auth).status)
            assertEquals(
                201,
                rawRequest(
                    port,
                    "MOVE",
                    "/Download/hello.txt",
                    auth = auth,
                    extraHeaders = mapOf("Destination" to "http://127.0.0.1:$port/Documents/Sub/moved.txt"),
                ).status,
            )
            assertEquals("Hello Dolphin WebDAV!", File(docs, "Sub/moved.txt").readText())
            assertFalse(File(dl, "hello.txt").exists())

            assertEquals(204, rawRequest(port, "DELETE", "/Documents/Sub/moved.txt", auth = auth).status)
            assertFalse(File(docs, "Sub/moved.txt").exists())

            // Cannot delete top-level root alias
            assertEquals(403, rawRequest(port, "DELETE", "/Download", auth = auth).status)

            // Traversal attempts blocked
            assertEquals(403, rawRequest(port, "GET", "/Download/../secret.txt", auth = auth).status)
            assertEquals(403, rawRequest(port, "GET", "/../etc/passwd", auth = auth).status)
            assertTrue(outside.exists())
        } finally {
            server.stop()
        }

        // Token wiped on stop
        val stopped = server.statusSnapshot(includeToken = true)
        assertFalse(stopped.active)
        assertNull(stopped.token)
    }

    @Test
    fun media_api_list_thumb_and_range_streaming_with_bearer_auth() {
        val dcim = tempFolder.newFolder("DCIM")
        val cam = File(dcim, "Camera").apply { mkdirs() }
        val photo = File(cam, "IMG_001.jpg").apply {
            writeBytes(byteArrayOf(0xFF.toByte(), 0xD8.toByte(), 0xFF.toByte(), 0xE0.toByte(), 1, 2, 3, 4, 5, 6, 7, 8))
            setLastModified(1_700_000_000_000L)
        }
        val video = File(cam, "VID_002.mp4").apply {
            writeBytes("0123456789ABCDEF".toByteArray(StandardCharsets.UTF_8))
            setLastModified(1_700_000_100_000L)
        }
        File(cam, "notes.txt").apply { writeText("ignore me") }

        val fakeThumb = byteArrayOf(0xFF.toByte(), 0xD8.toByte(), 1, 2)
        val server = WebDavStorageServer(
            rootsProvider = { linkedMapOf("DCIM" to dcim) },
            thumbGenerator = { _, _ -> Pair(fakeThumb, "image/jpeg") },
        )
        val snap = server.start(bindPort = 0, allowedPeerIp = "127.0.0.1")
        try {
            val port = snap.port
            val bearer = "Bearer ${snap.token!!}"

            assertEquals(401, rawRequest(port, "GET", "/api/media/list").status)
            assertEquals(401, rawRequest(port, "GET", "/api/media/list", auth = "Bearer wrong").status)

            val list = rawRequest(port, "GET", "/api/media/list", auth = bearer)
            assertEquals(200, list.status)
            assertTrue(list.headers.contains("application/json", ignoreCase = true))
            assertTrue(list.body.contains("IMG_001.jpg"))
            assertTrue(list.body.contains("VID_002.mp4"))
            assertFalse(list.body.contains("notes.txt"))
            assertTrue(list.body.indexOf("VID_002.mp4") < list.body.indexOf("IMG_001.jpg"))

            val vidId = WebDavStorageServer.mediaIdForRelPath("DCIM/Camera/${video.name}")
            val imgId = WebDavStorageServer.mediaIdForRelPath("DCIM/Camera/${photo.name}")

            val thumb = rawRequest(port, "GET", "/api/media/thumb/$imgId", auth = bearer)
            assertEquals(200, thumb.status)
            assertTrue(thumb.headers.contains("image/jpeg", ignoreCase = true))

            val partial = rawRequest(
                port,
                "GET",
                "/api/media/file/$vidId",
                auth = bearer,
                extraHeaders = mapOf("Range" to "bytes=0-9"),
            )
            assertEquals(206, partial.status)
            assertTrue(partial.headers.contains("video/mp4", ignoreCase = true))
            assertTrue(partial.headers.contains("Accept-Ranges: bytes", ignoreCase = true))
            assertEquals("0123456789", partial.body)

            assertEquals(404, rawRequest(port, "GET", "/api/media/file/000000000000000000000000", auth = bearer).status)
        } finally {
            server.stop()
        }
    }

    @Test
    fun xmlEscape_and_verifyBasicAuth_helpers() {
        assertEquals("&lt;a&amp;b&gt;&quot;&apos;", WebDavStorageServer.xmlEscape("<a&b>\"'"))
        val header = basicHeader("ecosystem", "tok123")
        assertTrue(WebDavStorageServer.verifyBasicAuth(header, "ecosystem", "tok123"))
        assertFalse(WebDavStorageServer.verifyBasicAuth(header, "ecosystem", "tok124"))
        assertFalse(WebDavStorageServer.verifyBasicAuth("Bearer tok123", "ecosystem", "tok123"))
        assertTrue(WebDavStorageServer.verifyAuth("Bearer tok123", "ecosystem", "tok123"))
        assertFalse(WebDavStorageServer.verifyAuth("Bearer tok124", "ecosystem", "tok123"))
    }
}
