package com.ecosystem.client

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.media.ThumbnailUtils
import android.os.Build
import android.os.Environment
import android.util.Size
import java.io.BufferedInputStream
import java.io.BufferedOutputStream
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.io.InputStream
import java.io.OutputStream
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.URI
import java.net.URLDecoder
import java.net.URLEncoder
import java.nio.charset.StandardCharsets
import java.security.MessageDigest
import java.security.SecureRandom
import java.text.SimpleDateFormat
import java.util.Base64
import java.util.Date
import java.util.Locale
import java.util.TimeZone
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Lightweight, zero-dependency RFC 4918 WebDAV + authenticated REST Media API server.
 *
 * Security properties:
 * - Fresh 256-bit random per-session token generated on `start()` and wiped on `stop()`.
 * - Constant-time HTTP Basic Auth (Dolphin WebDAV) and Bearer token auth (ecosystem-gallery API).
 * - Optional remote IP allowlist bound to the authenticated PC peer.
 * - Strict canonical path confinement inside configured storage roots (blocks `..` & null bytes).
 * - Never logs tokens, headers, or user file names.
 */
class WebDavStorageServer(
    private val rootsProvider: () -> Map<String, File> = { defaultAndroidRoots() },
    private val thumbGenerator: (File, String) -> Pair<ByteArray, String>? = { file, ext ->
        defaultAndroidThumbnail(file, ext)
    },
) {
    constructor(customRoots: Map<String, File>) : this({ customRoots })

    data class ResolvedWebDavPath(
        val isVirtualRoot: Boolean,
        val rootAlias: String? = null,
        val file: File? = null,
        val forbidden: Boolean = false,
    )

    data class MediaEntry(
        val id: String,
        val name: String,
        val folder: String,
        val relPath: String,
        val ext: String,
        val kind: String,
        val mimeType: String,
        val sizeBytes: Long,
        val modifiedAt: Long,
        val file: File,
    )

    data class StatusSnapshot(
        val active: Boolean,
        val port: Int,
        val username: String,
        val token: String?,
        val roots: List<String>,
        val error: String? = null,
    )

    private val running = AtomicBoolean(false)
    private var serverSocket: ServerSocket? = null
    private var acceptThread: Thread? = null
    private var pool: ExecutorService? = null
    private val mediaIndex = ConcurrentHashMap<String, MediaEntry>()

    @Volatile
    private var sessionToken: String? = null

    @Volatile
    private var allowedRemoteIp: String? = null

    @Volatile
    private var activeRoots: Map<String, File> = emptyMap()

    @Volatile
    private var boundPort: Int = 0

    @Volatile
    private var lastError: String? = null

    @Synchronized
    fun start(
        bindPort: Int = 0,
        allowedPeerIp: String? = null,
    ): StatusSnapshot {
        if (running.get() && serverSocket != null && !(serverSocket?.isClosed ?: true)) {
            if (!allowedPeerIp.isNullOrBlank()) {
                allowedRemoteIp = allowedPeerIp.trim()
            }
            return statusSnapshot(includeToken = true)
        }
        return try {
            val roots = rootsProvider()
                .filterKeys { it.isNotBlank() && !it.contains('/') && !it.contains('\\') && it != "." && it != ".." }
                .filterValues { it.exists() || it.mkdirs() }
            if (roots.isEmpty()) {
                lastError = "No accessible storage folders found"
                return statusSnapshot(includeToken = false)
            }

            val ss = ServerSocket()
            ss.reuseAddress = true
            ss.bind(InetSocketAddress("0.0.0.0", bindPort))
            val tokenBytes = ByteArray(32)
            SecureRandom().nextBytes(tokenBytes)
            val newToken = tokenBytes.joinToString("") { "%02x".format(it) }

            serverSocket = ss
            boundPort = ss.localPort
            sessionToken = newToken
            allowedRemoteIp = allowedPeerIp?.trim()?.takeIf { it.isNotEmpty() }
            activeRoots = roots
            mediaIndex.clear()
            lastError = null
            running.set(true)

            val executor = Executors.newFixedThreadPool(MAX_WORKERS) { r ->
                Thread(r, "eco-webdav-worker").apply { isDaemon = true }
            }
            pool = executor

            val thread = Thread({
                while (running.get()) {
                    val sock = try {
                        ss.accept()
                    } catch (_: Exception) {
                        break
                    }
                    executor.execute {
                        handleClient(sock)
                    }
                }
            }, "eco-webdav-accept").apply { isDaemon = true }
            acceptThread = thread
            thread.start()

            statusSnapshot(includeToken = true)
        } catch (e: Exception) {
            lastError = e.message ?: "Failed to start WebDAV server"
            stop()
            statusSnapshot(includeToken = false)
        }
    }

    @Synchronized
    fun stop() {
        running.set(false)
        sessionToken = null
        allowedRemoteIp = null
        boundPort = 0
        mediaIndex.clear()
        try {
            serverSocket?.close()
        } catch (_: Exception) {
        }
        serverSocket = null
        try {
            pool?.shutdownNow()
        } catch (_: Exception) {
        }
        pool = null
        acceptThread = null
    }

    fun isRunning(): Boolean = running.get()

    fun getPort(): Int = boundPort

    fun statusSnapshot(includeToken: Boolean): StatusSnapshot {
        val active = running.get() && boundPort > 0 && !sessionToken.isNullOrEmpty()
        return StatusSnapshot(
            active = active,
            port = if (active) boundPort else 0,
            username = DEFAULT_USERNAME,
            token = if (active && includeToken) sessionToken else null,
            roots = if (active) activeRoots.keys.sorted() else emptyList(),
            error = lastError,
        )
    }

    private fun handleClient(socket: Socket) {
        socket.use { sock ->
            try {
                sock.soTimeout = SOCKET_TIMEOUT_MS
                val peerIp = sock.inetAddress?.hostAddress ?: ""
                val expectedIp = allowedRemoteIp
                if (!expectedIp.isNullOrBlank() && !isIpAllowed(peerIp, expectedIp)) {
                    val out = BufferedOutputStream(sock.getOutputStream())
                    writeSimple(out, 403, "Forbidden", "Peer IP not authorized")
                    return
                }

                val input = BufferedInputStream(sock.getInputStream())
                val out = BufferedOutputStream(sock.getOutputStream())

                val reqLine = readAsciiLine(input) ?: return
                val reqParts = reqLine.split(" ")
                if (reqParts.size < 2) {
                    writeSimple(out, 400, "Bad Request", "Malformed request line")
                    return
                }
                val method = reqParts[0].uppercase(Locale.ROOT)
                val rawTarget = reqParts[1]

                val headers = mutableMapOf<String, String>()
                var headerCount = 0
                while (headerCount < MAX_HEADERS) {
                    val line = readAsciiLine(input) ?: return
                    if (line.isEmpty()) break
                    val colon = line.indexOf(':')
                    if (colon > 0) {
                        val key = line.substring(0, colon).trim().lowercase(Locale.ROOT)
                        val value = line.substring(colon + 1).trim()
                        headers[key] = value
                    }
                    headerCount++
                }

                val token = sessionToken
                if (token.isNullOrEmpty() || !verifyAuth(headers["authorization"], DEFAULT_USERNAME, token)) {
                    writeHeaders(
                        out,
                        401,
                        "Unauthorized",
                        mapOf(
                            "WWW-Authenticate" to "Basic realm=\"Ecosystem Phone\"",
                            "Content-Length" to "0",
                        ),
                    )
                    out.flush()
                    return
                }

                val pathOnly = rawTarget.substringBefore('?')
                val queryStr = rawTarget.substringAfter('?', "")

                if (pathOnly.startsWith("/api/media/")) {
                    handleMediaApi(out, method, pathOnly, queryStr, headers["range"])
                    return
                }

                val resolved = resolveSafePath(pathOnly, activeRoots)
                if (resolved.forbidden) {
                    writeSimple(out, 403, "Forbidden", "Path not allowed")
                    return
                }

                when (method) {
                    "OPTIONS" -> {
                        writeHeaders(
                            out,
                            200,
                            "OK",
                            mapOf(
                                "DAV" to "1",
                                "MS-Author-Via" to "DAV",
                                "Allow" to "OPTIONS, GET, HEAD, PUT, DELETE, PROPFIND, MKCOL, MOVE, COPY",
                                "Content-Length" to "0",
                            ),
                        )
                        out.flush()
                    }
                    "PROPFIND" -> handlePropfind(out, pathOnly, resolved, headers["depth"])
                    "GET" -> handleGet(out, resolved, sendBody = true, rangeHeader = headers["range"])
                    "HEAD" -> handleGet(out, resolved, sendBody = false, rangeHeader = headers["range"])
                    "PUT" -> handlePut(input, out, resolved, headers["content-length"]?.toLongOrNull())
                    "MKCOL" -> handleMkcol(out, resolved)
                    "DELETE" -> handleDelete(out, resolved)
                    "MOVE" -> handleMoveOrCopy(out, resolved, headers["destination"], isMove = true)
                    "COPY" -> handleMoveOrCopy(out, resolved, headers["destination"], isMove = false)
                    else -> writeSimple(out, 405, "Method Not Allowed", "Unsupported method")
                }
            } catch (_: Exception) {
                // Swallow abrupt client disconnects without leaking details
            }
        }
    }

    private fun handleMediaApi(
        out: OutputStream,
        method: String,
        pathOnly: String,
        queryStr: String,
        rangeHeader: String?,
    ) {
        if (method != "GET" && method != "HEAD") {
            writeSimple(out, 405, "Method Not Allowed", "Use GET or HEAD")
            return
        }
        when {
            pathOnly == "/api/media/list" -> handleMediaList(out, queryStr, sendBody = method == "GET")
            pathOnly.startsWith("/api/media/thumb/") -> {
                val id = pathOnly.removePrefix("/api/media/thumb/").trim()
                handleMediaThumb(out, id, sendBody = method == "GET")
            }
            pathOnly.startsWith("/api/media/file/") -> {
                val id = pathOnly.removePrefix("/api/media/file/").trim()
                handleMediaFile(out, id, sendBody = method == "GET", rangeHeader = rangeHeader)
            }
            else -> writeSimple(out, 404, "Not Found", "Unknown media endpoint")
        }
    }

    private fun rebuildMediaIndex(): List<MediaEntry> {
        val entries = ArrayList<MediaEntry>()
        val seenIds = HashSet<String>()

        fun walkDir(rootAlias: String, rootCanon: String, dir: File, depth: Int) {
            if (depth > MAX_MEDIA_SCAN_DEPTH || entries.size >= MAX_MEDIA_ITEMS) return
            val children = dir.listFiles() ?: return
            for (child in children) {
                if (entries.size >= MAX_MEDIA_ITEMS) break
                val name = child.name
                if (name.startsWith(".")) continue
                if (child.isDirectory) {
                    walkDir(rootAlias, rootCanon, child, depth + 1)
                } else if (child.isFile) {
                    val ext = name.substringAfterLast('.', "").lowercase(Locale.ROOT)
                    val kind = when {
                        IMAGE_EXTENSIONS.contains(ext) -> "image"
                        VIDEO_EXTENSIONS.contains(ext) -> "video"
                        else -> continue
                    }
                    val canon = try {
                        child.canonicalPath
                    } catch (_: Exception) {
                        continue
                    }
                    if (!canon.startsWith("$rootCanon${File.separator}")) continue
                    val relUnderRoot = canon.removePrefix("$rootCanon${File.separator}").replace(File.separatorChar, '/')
                    val relPath = "$rootAlias/$relUnderRoot"
                    val id = mediaIdForRelPath(relPath)
                    val folder = if (relUnderRoot.contains('/')) {
                        "$rootAlias/${relUnderRoot.substringBeforeLast('/')}"
                    } else {
                        rootAlias
                    }
                    val entry = MediaEntry(
                        id = id,
                        name = name,
                        folder = folder,
                        relPath = relPath,
                        ext = ext,
                        kind = kind,
                        mimeType = mimeTypeForExtension(ext),
                        sizeBytes = child.length(),
                        modifiedAt = (child.lastModified() / 1000L).coerceAtLeast(0L),
                        file = child,
                    )
                    mediaIndex[id] = entry
                    seenIds.add(id)
                    entries.add(entry)
                }
            }
        }

        for ((alias, dir) in activeRoots.toSortedMap()) {
            if (!dir.exists() || !dir.isDirectory) continue
            val rootCanon = try {
                dir.canonicalPath
            } catch (_: Exception) {
                continue
            }
            walkDir(alias, rootCanon, dir, 0)
        }
        mediaIndex.keys.retainAll(seenIds)
        entries.sortWith(compareByDescending<MediaEntry> { it.modifiedAt }.thenBy { it.name.lowercase(Locale.ROOT) })
        return entries
    }

    private fun handleMediaList(out: OutputStream, queryStr: String, sendBody: Boolean) {
        val params = parseQueryParams(queryStr)
        val limit = (params["limit"]?.toIntOrNull() ?: DEFAULT_MEDIA_LIMIT).coerceIn(1, MAX_MEDIA_ITEMS)
        val offset = (params["offset"]?.toIntOrNull() ?: 0).coerceAtLeast(0)

        val all = rebuildMediaIndex()
        val slice = if (offset >= all.size) {
            emptyList()
        } else {
            all.subList(offset, minOf(offset + limit, all.size))
        }

        val sb = StringBuilder(slice.size * 160 + 64)
        sb.append("{\"items\":[")
        for ((idx, item) in slice.withIndex()) {
            if (idx > 0) sb.append(',')
            sb.append("{\"id\":\"").append(jsonEscape(item.id))
            sb.append("\",\"name\":\"").append(jsonEscape(item.name))
            sb.append("\",\"folder\":\"").append(jsonEscape(item.folder))
            sb.append("\",\"rel_path\":\"").append(jsonEscape(item.relPath))
            sb.append("\",\"ext\":\"").append(jsonEscape(item.ext))
            sb.append("\",\"kind\":\"").append(jsonEscape(item.kind))
            sb.append("\",\"mime_type\":\"").append(jsonEscape(item.mimeType))
            sb.append("\",\"size_bytes\":").append(item.sizeBytes)
            sb.append(",\"modified_at\":").append(item.modifiedAt)
            sb.append('}')
        }
        sb.append("],\"total\":").append(all.size).append('}')
        val body = sb.toString().toByteArray(StandardCharsets.UTF_8)
        writeHeaders(
            out,
            200,
            "OK",
            mapOf(
                "Content-Type" to "application/json; charset=utf-8",
                "Cache-Control" to "no-cache",
                "Content-Length" to body.size.toString(),
            ),
        )
        if (sendBody) {
            out.write(body)
        }
        out.flush()
    }

    private fun lookupMediaEntry(id: String): MediaEntry? {
        if (!isSafeMediaId(id)) return null
        mediaIndex[id]?.let { if (it.file.isFile) return it }
        rebuildMediaIndex()
        return mediaIndex[id]?.takeIf { it.file.isFile }
    }

    private fun handleMediaThumb(out: OutputStream, id: String, sendBody: Boolean) {
        val entry = lookupMediaEntry(id)
        if (entry == null) {
            writeSimple(out, 404, "Not Found", "Media item not found")
            return
        }
        val generated = try {
            thumbGenerator(entry.file, entry.ext)
        } catch (_: Throwable) {
            null
        }
        val (bytes, mime) = generated ?: if (entry.kind == "image" && entry.sizeBytes <= MAX_RAW_THUMB_FALLBACK_BYTES) {
            try {
                Pair(entry.file.readBytes(), entry.mimeType)
            } catch (_: Exception) {
                writeSimple(out, 500, "Internal Server Error", "Failed to read thumbnail")
                return
            }
        } else {
            writeSimple(out, 404, "Not Found", "Thumbnail unavailable")
            return
        }

        writeHeaders(
            out,
            200,
            "OK",
            mapOf(
                "Content-Type" to mime,
                "Cache-Control" to "max-age=86400",
                "Content-Length" to bytes.size.toString(),
            ),
        )
        if (sendBody) {
            out.write(bytes)
        }
        out.flush()
    }

    private fun handleMediaFile(
        out: OutputStream,
        id: String,
        sendBody: Boolean,
        rangeHeader: String?,
    ) {
        val entry = lookupMediaEntry(id)
        if (entry == null) {
            writeSimple(out, 404, "Not Found", "Media item not found")
            return
        }
        serveFileWithRange(out, entry.file, entry.mimeType, sendBody, rangeHeader)
    }

    private fun handlePropfind(
        out: OutputStream,
        requestPath: String,
        resolved: ResolvedWebDavPath,
        depthHeader: String?,
    ) {
        val depth = depthHeader?.trim() ?: "1"
        val sb = StringBuilder(1024)
        sb.append("<?xml version=\"1.0\" encoding=\"utf-8\"?>")
        sb.append("<D:multistatus xmlns:D=\"DAV:\">")

        if (resolved.isVirtualRoot) {
            appendCollectionResponse(sb, "/", "Ecosystem Phone", System.currentTimeMillis())
            if (depth != "0") {
                for ((alias, dir) in activeRoots.toSortedMap()) {
                    val href = "/${encodePathSegment(alias)}/"
                    val mtime = if (dir.exists()) dir.lastModified() else System.currentTimeMillis()
                    appendCollectionResponse(sb, href, alias, mtime)
                }
            }
        } else {
            val file = resolved.file
            if (file == null || !file.exists()) {
                writeSimple(out, 404, "Not Found", "Resource not found")
                return
            }
            val cleanBase = normalizeHref(requestPath, file.isDirectory)
            if (file.isDirectory) {
                val display = if (cleanBase == "/${resolved.rootAlias}/") resolved.rootAlias ?: file.name else file.name
                appendCollectionResponse(sb, cleanBase, display, file.lastModified())
                if (depth != "0") {
                    val children = file.listFiles()?.sortedBy { it.name.lowercase(Locale.ROOT) } ?: emptyList()
                    for (child in children) {
                        if (child.name.startsWith(".")) continue
                        val childHref = cleanBase + encodePathSegment(child.name) + if (child.isDirectory) "/" else ""
                        if (child.isDirectory) {
                            appendCollectionResponse(sb, childHref, child.name, child.lastModified())
                        } else {
                            appendFileResponse(sb, childHref, child.name, child.length(), child.lastModified())
                        }
                    }
                }
            } else {
                appendFileResponse(sb, cleanBase, file.name, file.length(), file.lastModified())
            }
        }

        sb.append("</D:multistatus>")
        val body = sb.toString().toByteArray(StandardCharsets.UTF_8)
        writeHeaders(
            out,
            207,
            "Multi-Status",
            mapOf(
                "Content-Type" to "application/xml; charset=utf-8",
                "Content-Length" to body.size.toString(),
            ),
        )
        out.write(body)
        out.flush()
    }

    private fun handleGet(
        out: OutputStream,
        resolved: ResolvedWebDavPath,
        sendBody: Boolean,
        rangeHeader: String?,
    ) {
        if (resolved.isVirtualRoot) {
            writeSimple(out, 405, "Method Not Allowed", "Root is a directory")
            return
        }
        val file = resolved.file
        if (file == null || !file.exists()) {
            writeSimple(out, 404, "Not Found", "File not found")
            return
        }
        if (file.isDirectory) {
            writeSimple(out, 405, "Method Not Allowed", "Cannot GET a directory")
            return
        }
        val ext = file.name.substringAfterLast('.', "").lowercase(Locale.ROOT)
        serveFileWithRange(out, file, mimeTypeForExtension(ext), sendBody, rangeHeader)
    }

    private fun serveFileWithRange(
        out: OutputStream,
        file: File,
        contentType: String,
        sendBody: Boolean,
        rangeHeader: String?,
    ) {
        val totalLen = file.length()
        val range = parseSingleByteRange(rangeHeader, totalLen)
        if (rangeHeader != null && range == null && totalLen > 0) {
            writeHeaders(
                out,
                416,
                "Range Not Satisfiable",
                mapOf(
                    "Content-Range" to "bytes */$totalLen",
                    "Content-Length" to "0",
                ),
            )
            out.flush()
            return
        }

        val start = range?.first ?: 0L
        val end = range?.last ?: (totalLen - 1L).coerceAtLeast(0L)
        val contentLen = if (totalLen == 0L) 0L else (end - start + 1L)

        val headers = mutableMapOf(
            "Content-Type" to contentType,
            "Accept-Ranges" to "bytes",
            "Content-Length" to contentLen.toString(),
            "Last-Modified" to formatHttpDate(file.lastModified()),
        )
        if (range != null) {
            headers["Content-Range"] = "bytes $start-$end/$totalLen"
            writeHeaders(out, 206, "Partial Content", headers)
        } else {
            writeHeaders(out, 200, "OK", headers)
        }

        if (sendBody && contentLen > 0L) {
            FileInputStream(file).use { fis ->
                if (start > 0L) {
                    var skipped = 0L
                    while (skipped < start) {
                        val s = fis.skip(start - skipped)
                        if (s <= 0L) break
                        skipped += s
                    }
                }
                val buf = ByteArray(STREAM_BUF_SIZE)
                var remaining = contentLen
                while (remaining > 0L) {
                    val toRead = minOf(buf.size.toLong(), remaining).toInt()
                    val n = fis.read(buf, 0, toRead)
                    if (n <= 0) break
                    out.write(buf, 0, n)
                    remaining -= n
                }
            }
        }
        out.flush()
    }

    private fun handlePut(
        input: InputStream,
        out: OutputStream,
        resolved: ResolvedWebDavPath,
        contentLength: Long?,
    ) {
        if (resolved.isVirtualRoot || resolved.file == null) {
            writeSimple(out, 403, "Forbidden", "Cannot write directly to root")
            return
        }
        if (contentLength == null || contentLength < 0L) {
            writeSimple(out, 411, "Length Required", "Content-Length required")
            return
        }
        val target = resolved.file
        val parent = target.parentFile
        if (parent == null || !parent.exists() || !parent.isDirectory) {
            writeSimple(out, 409, "Conflict", "Parent directory does not exist")
            return
        }
        if (target.isDirectory) {
            writeSimple(out, 405, "Method Not Allowed", "Cannot PUT over a directory")
            return
        }
        val existed = target.exists()
        FileOutputStream(target).use { fos ->
            val buf = ByteArray(STREAM_BUF_SIZE)
            var remaining = contentLength
            while (remaining > 0L) {
                val toRead = minOf(buf.size.toLong(), remaining).toInt()
                val n = input.read(buf, 0, toRead)
                if (n <= 0) break
                fos.write(buf, 0, n)
                remaining -= n
            }
            fos.flush()
        }
        if (existed) {
            writeHeaders(out, 204, "No Content", mapOf("Content-Length" to "0"))
        } else {
            writeHeaders(out, 201, "Created", mapOf("Content-Length" to "0"))
        }
        out.flush()
    }

    private fun handleMkcol(out: OutputStream, resolved: ResolvedWebDavPath) {
        if (resolved.isVirtualRoot || resolved.file == null) {
            writeSimple(out, 405, "Method Not Allowed", "Cannot create root collection")
            return
        }
        val target = resolved.file
        if (target.exists()) {
            writeSimple(out, 405, "Method Not Allowed", "Already exists")
            return
        }
        val parent = target.parentFile
        if (parent == null || !parent.exists()) {
            writeSimple(out, 409, "Conflict", "Parent directory does not exist")
            return
        }
        if (target.mkdir()) {
            writeHeaders(out, 201, "Created", mapOf("Content-Length" to "0"))
            out.flush()
        } else {
            writeSimple(out, 403, "Forbidden", "Unable to create directory")
        }
    }

    private fun handleDelete(out: OutputStream, resolved: ResolvedWebDavPath) {
        if (resolved.isVirtualRoot || resolved.file == null || resolved.rootAlias == null) {
            writeSimple(out, 403, "Forbidden", "Cannot delete root")
            return
        }
        val rootDir = activeRoots[resolved.rootAlias]
        val target = resolved.file
        if (rootDir != null && target.canonicalPath == rootDir.canonicalPath) {
            writeSimple(out, 403, "Forbidden", "Cannot delete top-level storage root")
            return
        }
        if (!target.exists()) {
            writeSimple(out, 404, "Not Found", "Resource not found")
            return
        }
        val ok = if (target.isDirectory) target.deleteRecursively() else target.delete()
        if (ok) {
            writeHeaders(out, 204, "No Content", mapOf("Content-Length" to "0"))
            out.flush()
        } else {
            writeSimple(out, 403, "Forbidden", "Failed to delete resource")
        }
    }

    private fun handleMoveOrCopy(
        out: OutputStream,
        source: ResolvedWebDavPath,
        destinationHeader: String?,
        isMove: Boolean,
    ) {
        if (source.isVirtualRoot || source.file == null || source.rootAlias == null) {
            writeSimple(out, 403, "Forbidden", "Cannot move/copy virtual root")
            return
        }
        val destRaw = destinationHeader?.trim()
        if (destRaw.isNullOrEmpty()) {
            writeSimple(out, 400, "Bad Request", "Missing Destination header")
            return
        }
        val destPath = try {
            URI(destRaw).rawPath ?: destRaw
        } catch (_: Exception) {
            destRaw
        }
        val dest = resolveSafePath(destPath, activeRoots)
        if (dest.forbidden || dest.isVirtualRoot || dest.file == null) {
            writeSimple(out, 403, "Forbidden", "Invalid destination path")
            return
        }
        val srcFile = source.file
        if (!srcFile.exists()) {
            writeSimple(out, 404, "Not Found", "Source not found")
            return
        }
        val srcRoot = activeRoots[source.rootAlias]
        if (isMove && srcRoot != null && srcFile.canonicalPath == srcRoot.canonicalPath) {
            writeSimple(out, 403, "Forbidden", "Cannot move top-level storage root")
            return
        }
        val destFile = dest.file
        val destParent = destFile.parentFile
        if (destParent == null || !destParent.exists()) {
            writeSimple(out, 409, "Conflict", "Destination parent does not exist")
            return
        }
        val existed = destFile.exists()
        val ok = if (isMove) {
            if (existed) destFile.deleteRecursively()
            srcFile.renameTo(destFile) || run {
                val copied = srcFile.copyRecursively(destFile, overwrite = true)
                if (copied) srcFile.deleteRecursively()
                copied
            }
        } else {
            if (srcFile.isDirectory) {
                srcFile.copyRecursively(destFile, overwrite = true)
            } else {
                srcFile.copyTo(destFile, overwrite = true)
                true
            }
        }
        if (!ok) {
            writeSimple(out, 500, "Internal Server Error", "Operation failed")
            return
        }
        if (existed) {
            writeHeaders(out, 204, "No Content", mapOf("Content-Length" to "0"))
        } else {
            writeHeaders(out, 201, "Created", mapOf("Content-Length" to "0"))
        }
        out.flush()
    }

    private fun appendCollectionResponse(
        sb: StringBuilder,
        href: String,
        displayName: String,
        lastModifiedMs: Long,
    ) {
        sb.append("<D:response>")
        sb.append("<D:href>").append(xmlEscape(href)).append("</D:href>")
        sb.append("<D:propstat><D:prop>")
        sb.append("<D:displayname>").append(xmlEscape(displayName)).append("</D:displayname>")
        sb.append("<D:resourcetype><D:collection/></D:resourcetype>")
        sb.append("<D:getlastmodified>").append(formatHttpDate(lastModifiedMs)).append("</D:getlastmodified>")
        sb.append("</D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat>")
        sb.append("</D:response>")
    }

    private fun appendFileResponse(
        sb: StringBuilder,
        href: String,
        displayName: String,
        sizeBytes: Long,
        lastModifiedMs: Long,
    ) {
        sb.append("<D:response>")
        sb.append("<D:href>").append(xmlEscape(href)).append("</D:href>")
        sb.append("<D:propstat><D:prop>")
        sb.append("<D:displayname>").append(xmlEscape(displayName)).append("</D:displayname>")
        sb.append("<D:resourcetype/>")
        sb.append("<D:getcontentlength>").append(sizeBytes).append("</D:getcontentlength>")
        sb.append("<D:getlastmodified>").append(formatHttpDate(lastModifiedMs)).append("</D:getlastmodified>")
        sb.append("</D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat>")
        sb.append("</D:response>")
    }

    private fun writeSimple(out: OutputStream, code: Int, reason: String, bodyText: String) {
        val body = bodyText.toByteArray(StandardCharsets.UTF_8)
        writeHeaders(
            out,
            code,
            reason,
            mapOf(
                "Content-Type" to "text/plain; charset=utf-8",
                "Content-Length" to body.size.toString(),
            ),
        )
        out.write(body)
        out.flush()
    }

    private fun writeHeaders(
        out: OutputStream,
        code: Int,
        reason: String,
        headers: Map<String, String>,
    ) {
        val sb = StringBuilder(256)
        sb.append("HTTP/1.1 ").append(code).append(' ').append(reason).append("\r\n")
        for ((k, v) in headers) {
            sb.append(k).append(": ").append(v).append("\r\n")
        }
        sb.append("Connection: close\r\n\r\n")
        out.write(sb.toString().toByteArray(StandardCharsets.ISO_8859_1))
    }

    private fun readAsciiLine(input: InputStream): String? {
        val baos = ByteArrayOutputStream(128)
        var count = 0
        while (count < MAX_HEADER_LINE) {
            val b = input.read()
            if (b == -1) {
                return if (baos.size() == 0) null else baos.toString(StandardCharsets.ISO_8859_1.name())
            }
            if (b == '\n'.code) break
            if (b != '\r'.code) baos.write(b)
            count++
        }
        return baos.toString(StandardCharsets.ISO_8859_1.name())
    }

    companion object {
        const val DEFAULT_USERNAME = "ecosystem"
        private const val MAX_WORKERS = 8
        private const val SOCKET_TIMEOUT_MS = 15_000
        private const val MAX_HEADERS = 64
        private const val MAX_HEADER_LINE = 4096
        private const val STREAM_BUF_SIZE = 65_536
        private const val MAX_MEDIA_SCAN_DEPTH = 6
        private const val MAX_MEDIA_ITEMS = 2000
        private const val DEFAULT_MEDIA_LIMIT = 400
        private const val MAX_RAW_THUMB_FALLBACK_BYTES = 2 * 1024 * 1024L

        private val IMAGE_EXTENSIONS = setOf("jpg", "jpeg", "png", "gif", "webp", "bmp", "svg")
        private val VIDEO_EXTENSIONS = setOf("mp4", "mkv", "webm", "mov", "m4v")

        fun defaultAndroidRoots(): Map<String, File> = linkedMapOf(
            "DCIM" to Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DCIM),
            "Download" to Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS),
            "Documents" to Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOCUMENTS),
            "Pictures" to Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_PICTURES),
            "Movies" to Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_MOVIES),
            "Music" to Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_MUSIC),
        )

        fun defaultAndroidThumbnail(file: File, ext: String): Pair<ByteArray, String>? {
            if (ext == "svg") {
                return if (file.length() <= MAX_RAW_THUMB_FALLBACK_BYTES) {
                    Pair(file.readBytes(), "image/svg+xml")
                } else {
                    null
                }
            }
            if (VIDEO_EXTENSIONS.contains(ext)) {
                return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    val bmp = ThumbnailUtils.createVideoThumbnail(file, Size(360, 360), null)
                    val baos = ByteArrayOutputStream()
                    bmp.compress(Bitmap.CompressFormat.JPEG, 76, baos)
                    bmp.recycle()
                    Pair(baos.toByteArray(), "image/jpeg")
                } else {
                    null
                }
            }
            if (!IMAGE_EXTENSIONS.contains(ext)) return null
            val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
            BitmapFactory.decodeFile(file.absolutePath, bounds)
            val maxDim = maxOf(bounds.outWidth, bounds.outHeight)
            if (maxDim <= 0) return null
            var sample = 1
            while (maxDim / sample > 720) sample *= 2
            val opts = BitmapFactory.Options().apply { inSampleSize = sample }
            val decoded = BitmapFactory.decodeFile(file.absolutePath, opts) ?: return null
            val scaled = if (maxOf(decoded.width, decoded.height) > 360) {
                val factor = 360f / maxOf(decoded.width, decoded.height).toFloat()
                val w = (decoded.width * factor).toInt().coerceAtLeast(1)
                val h = (decoded.height * factor).toInt().coerceAtLeast(1)
                Bitmap.createScaledBitmap(decoded, w, h, true).also {
                    if (it !== decoded) decoded.recycle()
                }
            } else {
                decoded
            }
            val baos = ByteArrayOutputStream()
            scaled.compress(Bitmap.CompressFormat.JPEG, 78, baos)
            scaled.recycle()
            return Pair(baos.toByteArray(), "image/jpeg")
        }

        fun mimeTypeForExtension(ext: String): String = when (ext.lowercase(Locale.ROOT)) {
            "jpg", "jpeg" -> "image/jpeg"
            "png" -> "image/png"
            "webp" -> "image/webp"
            "gif" -> "image/gif"
            "bmp" -> "image/bmp"
            "svg" -> "image/svg+xml"
            "mp4", "m4v" -> "video/mp4"
            "webm" -> "video/webm"
            "mkv" -> "video/x-matroska"
            "mov" -> "video/quicktime"
            "avi" -> "video/x-msvideo"
            "pdf" -> "application/pdf"
            "txt" -> "text/plain; charset=utf-8"
            else -> "application/octet-stream"
        }

        fun mediaIdForRelPath(relPath: String): String {
            val digest = MessageDigest.getInstance("SHA-256")
                .digest(relPath.toByteArray(StandardCharsets.UTF_8))
            return buildString(24) {
                for (i in 0 until 12) {
                    append("%02x".format(digest[i]))
                }
            }
        }

        fun isSafeMediaId(id: String): Boolean {
            return id.length in 8..64 && id.all {
                it in '0'..'9' || it in 'a'..'f' || it in 'A'..'F'
            }
        }

        fun verifyAuth(
            authHeader: String?,
            expectedUser: String,
            expectedToken: String,
        ): Boolean {
            if (authHeader.isNullOrBlank()) return false
            if (authHeader.startsWith("Bearer ", ignoreCase = true)) {
                val presented = authHeader.substring(7).trim()
                return MessageDigest.isEqual(
                    presented.toByteArray(StandardCharsets.UTF_8),
                    expectedToken.toByteArray(StandardCharsets.UTF_8),
                )
            }
            return verifyBasicAuth(authHeader, expectedUser, expectedToken)
        }

        fun verifyBasicAuth(
            authHeader: String?,
            expectedUser: String,
            expectedToken: String,
        ): Boolean {
            if (authHeader.isNullOrBlank()) return false
            if (!authHeader.startsWith("Basic ", ignoreCase = true)) return false
            val encoded = authHeader.substring(6).trim()
            val decoded = try {
                String(Base64.getDecoder().decode(encoded), StandardCharsets.UTF_8)
            } catch (_: Exception) {
                return false
            }
            val expected = "$expectedUser:$expectedToken"
            return MessageDigest.isEqual(
                decoded.toByteArray(StandardCharsets.UTF_8),
                expected.toByteArray(StandardCharsets.UTF_8),
            )
        }

        fun isIpAllowed(peerIp: String, expectedIp: String): Boolean {
            val cleanPeer = peerIp.removePrefix("::ffff:")
            val cleanExpected = expectedIp.removePrefix("::ffff:")
            if (cleanPeer == "127.0.0.1" || cleanPeer == "::1") return true
            return cleanPeer == cleanExpected
        }

        fun resolveSafePath(
            rawPath: String,
            roots: Map<String, File>,
        ): ResolvedWebDavPath {
            val decoded = try {
                URLDecoder.decode(rawPath.replace("+", "%2B"), StandardCharsets.UTF_8.name())
            } catch (_: Exception) {
                return ResolvedWebDavPath(isVirtualRoot = false, forbidden = true)
            }
            if (decoded.indexOf('\u0000') >= 0 || decoded.contains('\\')) {
                return ResolvedWebDavPath(isVirtualRoot = false, forbidden = true)
            }
            val segments = decoded.split('/').filter { it.isNotEmpty() }
            if (segments.any { it == "." || it == ".." }) {
                return ResolvedWebDavPath(isVirtualRoot = false, forbidden = true)
            }
            if (segments.isEmpty()) {
                return ResolvedWebDavPath(isVirtualRoot = true)
            }
            val alias = segments[0]
            val rootDir = roots[alias]
                ?: return ResolvedWebDavPath(isVirtualRoot = false, rootAlias = alias, file = null)
            return try {
                val rootCanon = rootDir.canonicalPath
                var target = rootDir
                for (i in 1 until segments.size) {
                    target = File(target, segments[i])
                }
                val targetCanon = target.canonicalPath
                if (targetCanon != rootCanon && !targetCanon.startsWith("$rootCanon${File.separator}")) {
                    ResolvedWebDavPath(isVirtualRoot = false, forbidden = true)
                } else {
                    ResolvedWebDavPath(isVirtualRoot = false, rootAlias = alias, file = target)
                }
            } catch (_: Exception) {
                ResolvedWebDavPath(isVirtualRoot = false, forbidden = true)
            }
        }

        fun xmlEscape(raw: String): String {
            return buildString(raw.length) {
                for (ch in raw) {
                    when (ch) {
                        '&' -> append("&amp;")
                        '<' -> append("&lt;")
                        '>' -> append("&gt;")
                        '"' -> append("&quot;")
                        '\'' -> append("&apos;")
                        else -> append(ch)
                    }
                }
            }
        }

        fun jsonEscape(raw: String): String {
            return buildString(raw.length) {
                for (ch in raw) {
                    when (ch) {
                        '"' -> append("\\\"")
                        '\\' -> append("\\\\")
                        '\b' -> append("\\b")
                        '\u000C' -> append("\\f")
                        '\n' -> append("\\n")
                        '\r' -> append("\\r")
                        '\t' -> append("\\t")
                        else -> if (ch.code < 0x20) {
                            append("\\u%04x".format(ch.code))
                        } else {
                            append(ch)
                        }
                    }
                }
            }
        }

        fun formatHttpDate(millis: Long): String {
            val fmt = SimpleDateFormat("EEE, dd MMM yyyy HH:mm:ss 'GMT'", Locale.US)
            fmt.timeZone = TimeZone.getTimeZone("GMT")
            return fmt.format(Date(millis))
        }

        private fun parseQueryParams(queryStr: String): Map<String, String> {
            if (queryStr.isBlank()) return emptyMap()
            val map = LinkedHashMap<String, String>()
            for (pair in queryStr.split('&')) {
                val eq = pair.indexOf('=')
                if (eq > 0) {
                    val k = pair.substring(0, eq).trim()
                    val v = try {
                        URLDecoder.decode(pair.substring(eq + 1), StandardCharsets.UTF_8.name())
                    } catch (_: Exception) {
                        pair.substring(eq + 1)
                    }
                    map[k] = v
                }
            }
            return map
        }

        private fun encodePathSegment(segment: String): String =
            URLEncoder.encode(segment, StandardCharsets.UTF_8.name()).replace("+", "%20")

        private fun normalizeHref(rawPath: String, isDir: Boolean): String {
            val trimmed = rawPath.substringBefore('?').ifEmpty { "/" }
            val leading = if (trimmed.startsWith('/')) trimmed else "/$trimmed"
            return if (isDir && !leading.endsWith('/')) "$leading/" else leading
        }

        private fun parseSingleByteRange(header: String?, totalLen: Long): LongRange? {
            if (header.isNullOrBlank() || totalLen <= 0L) return null
            if (!header.startsWith("bytes=", ignoreCase = true)) return null
            val spec = header.substring(6).trim().substringBefore(',')
            val parts = spec.split('-', limit = 2)
            if (parts.size != 2) return null
            val startStr = parts[0].trim()
            val endStr = parts[1].trim()
            return try {
                if (startStr.isEmpty()) {
                    val suffix = endStr.toLong()
                    if (suffix <= 0L) return null
                    val start = (totalLen - suffix).coerceAtLeast(0L)
                    start until totalLen
                } else {
                    val start = startStr.toLong()
                    val end = if (endStr.isEmpty()) totalLen - 1L else endStr.toLong()
                    if (start < 0L || start >= totalLen || end < start) return null
                    start..minOf(end, totalLen - 1L)
                }
            } catch (_: Exception) {
                null
            }
        }
    }
}
