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
        private const val RETRY_BACKOFF_MS = 5_000L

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

    // Dedicated socket for request/reply commands (`clip_get`, `clip_set`, `launch`, `expand_notifications`, `mouse_hide`, etc.)
    private val lock = Any()
    private var socket: Socket? = null
    private var reader: BufferedReader? = null
    private var writer: PrintWriter? = null
    private var lastFailedConnectMs: Long = 0L

    // Separate socket for fire-and-forget commands (`key`, `longpress`, `tap`, `swipe`, `mouse_*`, `text`)
    private val writeLock = Any()
    private var writeSocket: Socket? = null
    private var writeReader: BufferedReader? = null
    private var writeWriter: PrintWriter? = null
    private var lastFailedWriteConnectMs: Long = 0L

    private data class ConnTriple(
        val socket: Socket,
        val reader: BufferedReader,
        val writer: PrintWriter
    )

    fun close() {
        synchronized(lock) {
            closeLocked()
        }
        synchronized(writeLock) {
            closeWriteLocked()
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

    private fun closeWriteLocked() {
        try { writeReader?.close() } catch (_: Exception) {}
        try { writeWriter?.close() } catch (_: Exception) {}
        try { writeSocket?.close() } catch (_: Exception) {}
        writeSocket = null
        writeReader = null
        writeWriter = null
    }

    private fun openAuthenticatedConn(): ConnTriple {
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
            return ConnTriple(s, br, pw)
        } catch (t: Throwable) {
            try { s.close() } catch (_: Exception) {}
            throw t
        }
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
        try {
            val conn = openAuthenticatedConn()
            lastFailedConnectMs = 0L
            socket = conn.socket
            reader = conn.reader
            writer = conn.writer
            return conn.reader to conn.writer
        } catch (t: Throwable) {
            lastFailedConnectMs = System.currentTimeMillis()
            throw t
        }
    }

    private fun ensureWriteConnectedLocked(): PrintWriter {
        val sock = writeSocket
        val w = writeWriter
        if (sock != null && !sock.isClosed && w != null) {
            return w
        }
        val now = System.currentTimeMillis()
        if (lastFailedWriteConnectMs > 0L && now - lastFailedWriteConnectMs < RETRY_BACKOFF_MS) {
            throw IllegalStateException("FastInputDaemon write backoff active")
        }
        try {
            val conn = openAuthenticatedConn()
            lastFailedWriteConnectMs = 0L
            writeSocket = conn.socket
            writeReader = conn.reader
            writeWriter = conn.writer
            return conn.writer
        } catch (t: Throwable) {
            lastFailedWriteConnectMs = System.currentTimeMillis()
            throw t
        }
    }

    fun sendCommand(command: String): Boolean {
        if (command.isBlank()) return false
        synchronized(writeLock) {
            for (attempt in 0..1) {
                try {
                    val pw = ensureWriteConnectedLocked()
                    pw.println(command)
                    if (!pw.checkError()) {
                        return true
                    }
                } catch (_: Exception) {
                }
                closeWriteLocked()
            }
        }
        return false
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

    fun sendKey(keycode: Int, longPress: Boolean = false): Boolean {
        val cmd = if (longPress) "longpress $keycode" else "key $keycode"
        return sendCommand(cmd)
    }

    fun sendTap(x: Int, y: Int): Boolean {
        return sendCommand("tap $x $y")
    }

    fun sendSwipe(x1: Int, y1: Int, x2: Int, y2: Int, durationMs: Int = 220): Boolean {
        return sendCommand("swipe $x1 $y1 $x2 $y2 ${durationMs.coerceIn(10, 5000)}")
    }

    fun sendMouseMove(dx: Double, dy: Double): Boolean {
        val cmd = formatMouseMoveCommand(dx, dy) ?: return false
        return sendCommand(cmd)
    }

    fun sendMouseClick(button: String?, state: String?): Boolean {
        val cmd = formatMouseClickCommand(button, state) ?: return false
        return sendCommand(cmd)
    }

    fun sendMouseScroll(dx: Double, dy: Double): Boolean {
        val cmd = formatMouseScrollCommand(dx, dy) ?: return false
        return sendCommand(cmd)
    }

    fun hideMouse(): Boolean {
        return request("mouse_hide", DEFAULT_READ_TIMEOUT_MS) == "OK"
    }

    fun injectText(text: String): Boolean {
        if (text.isEmpty()) return false
        val submitEnter = text.endsWith("\n")
        val clean = text.trimEnd('\r', '\n')
        if (clean.isEmpty()) {
            return if (submitEnter) sendKey(66) else false
        }
        val isSingleLinePrintableAscii = clean.all { it.code in 0x20..0x7E }
        if (isSingleLinePrintableAscii) {
            val ok = sendCommand("text $clean")
            if (ok && submitEnter) {
                sendKey(66)
            }
            return ok
        }
        if (!setClipboardText(clean)) {
            return false
        }
        try {
            Thread.sleep(60L)
        } catch (_: InterruptedException) {
        }
        val pasted = sendKey(279) // KEYCODE_PASTE
        if (pasted && submitEnter) {
            sendKey(66)
        }
        return pasted
    }

    fun launchApp(packageName: String): Boolean {
        if (packageName.isBlank()) return false
        return request("launch $packageName", 3500) == "OK"
    }

    fun expandNotifications(): Boolean {
        return request("expand_notifications", 2500) == "OK"
    }

    fun getClipboardText(): String? {
        return decodeClipGetReply(request("clip_get", DEFAULT_READ_TIMEOUT_MS))
    }

    fun setClipboardText(text: String): Boolean {
        if (text.isEmpty()) return false
        return request(encodeClipSetCommand(text), DEFAULT_READ_TIMEOUT_MS) == "OK"
    }
}
