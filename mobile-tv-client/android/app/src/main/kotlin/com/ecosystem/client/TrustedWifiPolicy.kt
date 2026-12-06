package com.ecosystem.client

object TrustedWifiPolicy {
    fun normalizeSsid(raw: String?): String? {
        if (raw == null) return null
        var s = raw.trim()
        if (s.length >= 2 && s.startsWith("\"") && s.endsWith("\"")) {
            s = s.substring(1, s.length - 1).trim()
        }
        if (s.isEmpty() || s.equals("<unknown ssid>", ignoreCase = true)) {
            return null
        }
        return s
    }

    fun parseTrustedSsids(csv: String?): List<String> {
        if (csv.isNullOrBlank()) return emptyList()
        return csv.split("\n")
            .flatMap { it.split(",") }
            .mapNotNull { normalizeSsid(it) }
            .distinct()
    }

    fun addSsidToCsv(csv: String?, ssid: String): String {
        val norm = normalizeSsid(ssid) ?: return parseTrustedSsids(csv).joinToString(",")
        val list = parseTrustedSsids(csv).toMutableList()
        if (norm !in list) list.add(norm)
        return list.joinToString(",")
    }

    fun removeSsidFromCsv(csv: String?, ssid: String): String {
        val norm = normalizeSsid(ssid) ?: return parseTrustedSsids(csv).joinToString(",")
        return parseTrustedSsids(csv).filter { it != norm }.joinToString(",")
    }

    fun isSsidAllowed(enabled: Boolean, currentSsid: String?, trustedCsv: String?): Boolean {
        if (!enabled) return true
        val trusted = parseTrustedSsids(trustedCsv)
        if (trusted.isEmpty()) return false
        val current = normalizeSsid(currentSsid) ?: return false
        return current in trusted
    }
}
