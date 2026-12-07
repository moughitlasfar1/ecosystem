package com.ecosystem.client

import android.content.Context
import java.io.BufferedReader
import java.io.File
import java.io.InputStreamReader
import java.io.OutputStreamWriter
import java.io.PrintWriter
import java.net.InetSocketAddress
import java.net.Socket
import java.util.Base64

/**
 * Authenticated localhost TCP client for `FastInputDaemon --tcp 8905`, used to access
 * background system clipboard via shell privileges (`com.android.shell`) without Accessibility APIs.
 */
class FastInputClient(private val context: Context) {
    companion object {
        const val FAST_INPUT_TCP_PORT = 8905
        private const val CONNECT_TIMEOUT_MS = 400
        private const val DEFAULT_READ_TIMEOUT_MS = 1500
        private const val RETRY_BACKOFF_MS = 10_000L

        @JvmStatic
        fun decodeClipGetReply(reply: String?): String? {
            if (reply == null || !reply.startsWith("CLIP ")) return null
            val b64 = reply.substring(5).trim()
            if (b64.isEmpty()) return null
            return try {
                val raw = Base64.getDecoder().decode(b64)
                val text = String(raw, Charsets.UTF_8)
                text.ifEmpty { null }
            } catch (_: Exception) {
                null
            }
        }

        @JvmStatic
        fun encodeClipSetCommand(text: String): String {
            val b64 = Base64.getEncoder().encodeToString(text.toByteArray(Charsets.UTF_8))
            return "clip_set $b64"
        }

        @JvmStatic
        fun formatMouseMoveCommand(dx: Double, dy: Double): String? {
            if (!dx.isFinite() || !dy.isFinite()) return null
            val cx = dx.coerceIn(-2000.0, 2000.0)
            val cy = dy.coerceIn(-2000.0, 2000.0)
            return String.format(java.util.Locale.US, "mouse_move %.2f %.2f", cx, cy)
        }

        @JvmStatic
        fun formatMouseClickCommand(button: String?, state: String?): String? {
            val cleanButton = when (button?.trim()?.lowercase()) {
                "left", "right", "middle" -> button.trim().lowercase()
                else -> return null
            }
            val cleanState = when (state?.trim()?.lowercase()) {
                "click", "down", "up" -> state.trim().lowercase()
                else -> return null
            }
            return "mouse_click $cleanButton $cleanState"
        }

        @JvmStatic
        fun formatMouseScrollCommand(dx: Double, dy: Double): String? {
            if (!dx.isFinite() || !dy.isFinite()) return null
            val cx = dx.coerceIn(-500.0, 500.0)
            val cy = dy.coerceIn(-500.0, 500.0)
            return String.format(java.util.Locale.US, "mouse_scroll %.2f %.2f", cx, cy)
        }

        fun ensureTokenFiles(context: Context, securityStore: DeviceSecurityStore? = null): String {
            val sec = securityStore ?: DeviceSecurityStore(context)
            val token = sec.getOrCreateFastInputToken()
            try {
                val payload = "$token\n"
                val internalFile = File(context.filesDir, "fast_input.token")
                internalFile.writeText(payload, Charsets.UTF_8)
                internalFile.setReadable(false, false)
                internalFile.setReadable(true, true)
                internalFile.setWritable(false, false)
                internalFile.setWritable(true, true)
                context.getExternalFilesDir(null)?.let { extDir ->
                    extDir.mkdirs()
                    val extFile = File(extDir, "fast_input.token")
                    extFile.writeText(payload, Charsets.UTF_8)
                }
            } catch (_: Exception) {
            }
            return token
        }
    }

    private val lock = Any()
    private var socket: Socket? = null
    private var reader: BufferedReader? = null
    private var writer: PrintWriter? = null
    private var lastFailedConnectMs: Long = 0L

    fun close() {
        synchronized(lock) {
            closeLocked()
        }
    }

    private fun closeLocked() {
        try { reader?.close() } catch (_: Exception) {}
        try { writer?.close() } catch (_: Exception) {}
        try { socket?.close() } catch (_: Exception) {}
        socket = null
        reader = null
        writer = null
    }

    private fun ensureConnectedLocked(): Pair<BufferedReader, PrintWriter> {
        val sock = socket
        val r = reader
        val w = writer
        if (sock != null && !sock.isClosed && r != null && w != null) {
            return r to w
        }
        val now = System.currentTimeMillis()
        if (lastFailedConnectMs > 0L && now - lastFailedConnectMs < RETRY_BACKOFF_MS) {
            throw IllegalStateException("FastInputDaemon backoff active")
        }
        val s = Socket()
        try {
            s.connect(InetSocketAddress("127.0.0.1", FAST_INPUT_TCP_PORT), CONNECT_TIMEOUT_MS)
            s.tcpNoDelay = true
            s.soTimeout = DEFAULT_READ_TIMEOUT_MS
            val br = BufferedReader(InputStreamReader(s.getInputStream(), Charsets.UTF_8))
            val pw = PrintWriter(OutputStreamWriter(s.getOutputStream(), Charsets.UTF_8), true)
            val banner = br.readLine() ?: throw IllegalStateException("EOF")
            if (banner.startsWith("READY_AUTH_REQUIRED")) {
                val token = ensureTokenFiles(context)
                pw.println("auth $token")
                val authResp = br.readLine()
                if (authResp != "OK") {
                    throw SecurityException("FastInputDaemon auth rejected")
                }
            }
            lastFailedConnectMs = 0L
            socket = s
            reader = br
            writer = pw
            return br to pw
        } catch (t: Throwable) {
            lastFailedConnectMs = System.currentTimeMillis()
            try { s.close() } catch (_: Exception) {}
            throw t
        }
    }

    fun request(command: String, readTimeoutMs: Int = DEFAULT_READ_TIMEOUT_MS): String? {
        synchronized(lock) {
            for (attempt in 0..1) {
                try {
                    val (br, pw) = ensureConnectedLocked()
                    socket?.soTimeout = readTimeoutMs
                    pw.println(command)
                    if (pw.checkError()) {
                        throw java.io.IOException("FastInputDaemon write error")
                    }
                    val line = br.readLine()
                    socket?.soTimeout = DEFAULT_READ_TIMEOUT_MS
                    if (line != null) return line
                } catch (_: Exception) {
                }
                closeLocked()
            }
        }
        return null
    }

    fun getClipboardText(): String? {
        return decodeClipGetReply(request("clip_get", DEFAULT_READ_TIMEOUT_MS))
    }

    fun setClipboardText(text: String): Boolean {
        if (text.isEmpty()) return false
        return request(encodeClipSetCommand(text), DEFAULT_READ_TIMEOUT_MS) == "OK"
    }
}
