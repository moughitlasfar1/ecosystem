package com.ecosystem.client

import android.content.Context
import android.os.Environment
import android.webkit.MimeTypeMap
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

/**
 * Sandboxed wireless storage browser for Phone -> PC over AEAD.
 * Strictly allows only 4 public user directories (`camera`, `screenshots`, `downloads`, `documents`)
 * and verifies canonical paths so path traversal (`..`) is impossible.
 */
object PhoneStorageHelper {
    val ALLOWED_FOLDERS = setOf("camera", "screenshots", "downloads", "documents")

    fun isAllowedFolder(folder: String): Boolean = folder in ALLOWED_FOLDERS

    fun isSafeRelativeFileName(relPath: String): Boolean {
        if (relPath.isBlank()) return false
        if (relPath.startsWith(".")) return false
        if (relPath.contains("/") || relPath.contains("\\") || relPath.contains("..")) return false
        return true
    }

    private fun resolveFolderRoot(folder: String): File? {
        return when (folder) {
            "camera" -> File(
                Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DCIM),
                "Camera"
            )
            "screenshots" -> File(
                Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_PICTURES),
                "Screenshots"
            )
            "downloads" -> Environment.getExternalStoragePublicDirectory(
                Environment.DIRECTORY_DOWNLOADS
            )
            "documents" -> Environment.getExternalStoragePublicDirectory(
                Environment.DIRECTORY_DOCUMENTS
            )
            else -> null
        }
    }

    fun listFolder(folder: String, limit: Int = 40): Pair<JSONArray, String?> {
        val root = resolveFolderRoot(folder)
            ?: return Pair(JSONArray(), "Unknown storage folder: $folder")
        if (!root.exists() || !root.isDirectory) {
            return Pair(JSONArray(), null)
        }
        val files = root.listFiles()
            ?.filter { it.isFile && !it.name.startsWith(".") }
            ?.sortedByDescending { it.lastModified() }
            ?.take(limit.coerceIn(1, 100))
            ?: return Pair(JSONArray(), "Storage permission needed on Phone")

        val arr = JSONArray()
        for (f in files) {
            val ext = f.extension.lowercase()
            val mime = MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext)
                ?: "application/octet-stream"
            arr.put(
                JSONObject()
                    .put("name", f.name)
                    .put("rel_path", f.name)
                    .put("size_bytes", f.length())
                    .put("modified_ms", f.lastModified())
                    .put("mime_type", mime)
            )
        }
        return Pair(arr, null)
    }

    /**
     * Stages a requested file from an allowlisted folder into `cacheDir/shared_inbox/`
     * so Dart's AEAD `TransferService` (`files.v2`) can upload it securely to the PC.
     */
    fun stageFileForPull(context: Context, folder: String, relPath: String): String? {
        if (!isAllowedFolder(folder) || !isSafeRelativeFileName(relPath)) return null
        val root = resolveFolderRoot(folder) ?: return null
        return try {
            val rootCanon = root.canonicalPath
            val target = File(root, relPath)
            if (!target.exists() || !target.isFile) return null
            if (!target.canonicalPath.startsWith("$rootCanon${File.separator}")) return null
            val inbox = File(context.cacheDir, "shared_inbox").apply { mkdirs() }
            val staged = File(inbox, target.name)
            target.copyTo(staged, overwrite = true)
            staged.absolutePath
        } catch (_: Exception) {
            null
        }
    }
}
