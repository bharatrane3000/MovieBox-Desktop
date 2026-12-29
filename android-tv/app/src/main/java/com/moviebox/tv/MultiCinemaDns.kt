package com.moviebox.tv

import okhttp3.Dns
import okhttp3.OkHttpClient
import okhttp3.Request
import org.json.JSONObject
import java.net.Inet4Address
import java.net.InetAddress
import java.net.UnknownHostException
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit

/**
 * Custom OkHttp DNS resolver for ExoPlayer streams on Android phones.
 *
 * Indian and restrictive mobile networks often block UDP port 53 or sinkhole
 * streaming CDN domains in carrier DNS. Trying Cloudflare/Google DNS-over-HTTPS
 * (direct IPs over port 443) before falling back to [Dns.SYSTEM] resolves streams
 * reliably while keeping localhost/LAN addresses fast via system DNS.
 */
object MultiCinemaDns : Dns {

    private const val CACHE_TTL_MS = 5 * 60 * 1000L
    private const val CACHE_MAX_ENTRIES = 512

    private data class CacheEntry(
        val expiresAtMs: Long,
        val addresses: List<InetAddress>,
    )

    private val cache = ConcurrentHashMap<String, CacheEntry>()

    private val dohEndpoints = listOf(
        "https://1.1.1.1/dns-query",
        "https://8.8.8.8/resolve",
        "https://1.0.0.1/dns-query",
        "https://[2606:4700:4700::1111]/dns-query",
        "https://[2001:4860:4860::8888]/resolve",
    )

    // Uses literal DoH IPs with default Dns.SYSTEM so OkHttp never recurses into MultiCinemaDns.
    private val dohClient = OkHttpClient.Builder()
        .connectTimeout(1500, TimeUnit.MILLISECONDS)
        .readTimeout(2000, TimeUnit.MILLISECONDS)
        .callTimeout(2500, TimeUnit.MILLISECONDS)
        .followRedirects(false)
        .build()

    override fun lookup(hostname: String): List<InetAddress> {
        val clean = hostname.trim().trimEnd('.')
        if (clean.isEmpty()) {
            throw UnknownHostException("Empty hostname")
        }

        if (isIpLiteral(clean) || isLocalHostname(clean)) {
            return Dns.SYSTEM.lookup(clean)
        }

        val key = clean.lowercase()
        val now = System.currentTimeMillis()
        cache[key]?.let { entry ->
            if (entry.expiresAtMs > now && entry.addresses.isNotEmpty()) {
                return entry.addresses
            }
            cache.remove(key)
        }

        val dohAddresses = lookupViaDoh(clean)
        if (dohAddresses.isNotEmpty()) {
            putCache(key, now, dohAddresses)
            return dohAddresses
        }

        val systemAddresses = try {
            Dns.SYSTEM.lookup(clean).filter { isPublicAddress(it) }
        } catch (_: UnknownHostException) {
            emptyList()
        }
        if (systemAddresses.isNotEmpty()) {
            putCache(key, now, systemAddresses)
            return systemAddresses
        }

        throw UnknownHostException("MultiCinema DNS lookup failed for $hostname")
    }

    private fun putCache(key: String, nowMs: Long, addresses: List<InetAddress>) {
        if (cache.size >= CACHE_MAX_ENTRIES) {
            val iter = cache.entries.iterator()
            while (iter.hasNext()) {
                if (iter.next().value.expiresAtMs <= nowMs) {
                    iter.remove()
                }
            }
            if (cache.size >= CACHE_MAX_ENTRIES) {
                cache.clear()
            }
        }
        cache[key] = CacheEntry(nowMs + CACHE_TTL_MS, addresses)
    }

    private fun lookupViaDoh(host: String): List<InetAddress> {
        if (!isSafeDnsHost(host)) return emptyList()
        for (endpoint in dohEndpoints) {
            val v4 = queryRecord(endpoint, host, "A")
            val v6 = if (v4.isEmpty()) queryRecord(endpoint, host, "AAAA") else emptyList()
            val combined = (v4 + v6).distinct()
            if (combined.isNotEmpty()) {
                return combined
            }
        }
        return emptyList()
    }

    private fun queryRecord(endpoint: String, host: String, rrType: String): List<InetAddress> {
        val url = "$endpoint?name=$host&type=$rrType"
        val request = Request.Builder()
            .url(url)
            .header("Accept", "application/dns-json")
            .build()
        return try {
            dohClient.newCall(request).execute().use { resp ->
                if (!resp.isSuccessful) return emptyList()
                val body = resp.body?.string() ?: return emptyList()
                parseDohJson(body)
            }
        } catch (_: Exception) {
            emptyList()
        }
    }

    private fun parseDohJson(jsonText: String): List<InetAddress> {
        return try {
            val obj = JSONObject(jsonText)
            if (obj.has("Status") && obj.optInt("Status", 0) != 0) {
                return emptyList()
            }
            val answers = obj.optJSONArray("Answer") ?: return emptyList()
            val result = ArrayList<InetAddress>(answers.length())
            for (i in 0 until answers.length()) {
                val item = answers.optJSONObject(i) ?: continue
                val rrType = item.optInt("type", -1)
                if (rrType != 1 && rrType != 28) continue
                val data = item.optString("data", "").trim()
                if (data.isEmpty() || !isIpLiteral(data)) continue
                val addr = InetAddress.getByName(data)
                if (isPublicAddress(addr)) {
                    result.add(addr)
                }
            }
            result
        } catch (_: Exception) {
            emptyList()
        }
    }

    private fun isPublicAddress(addr: InetAddress): Boolean {
        return !(addr.isLoopbackAddress
            || addr.isAnyLocalAddress
            || addr.isLinkLocalAddress
            || addr.isSiteLocalAddress
            || addr.isMulticastAddress)
    }

    private fun isLocalHostname(host: String): Boolean {
        val lower = host.lowercase()
        return lower == "localhost"
            || lower.endsWith(".localhost")
            || lower.endsWith(".local")
            || lower.endsWith(".internal")
            || lower.endsWith(".lan")
            || lower.endsWith(".home")
    }

    private fun isSafeDnsHost(host: String): Boolean {
        return host.length <= 253 && host.all { ch ->
            ch in 'a'..'z' || ch in 'A'..'Z' || ch in '0'..'9' || ch == '-' || ch == '.' || ch == '_'
        }
    }

    private fun isIpLiteral(host: String): Boolean {
        if (host.contains(':')) {
            val stripped = host.removePrefix("[").removeSuffix("]")
            return stripped.isNotEmpty() && stripped.all { ch ->
                ch in '0'..'9' || ch in 'a'..'f' || ch in 'A'..'F' || ch == ':' || ch == '.'
            }
        }
        val parts = host.split('.')
        if (parts.size != 4) return false
        return parts.all { part ->
            val num = part.toIntOrNull() ?: return@all false
            num in 0..255
        }
    }

    @Suppress("unused")
    private fun preferV4Order(list: List<InetAddress>): List<InetAddress> {
        return list.sortedBy { if (it is Inet4Address) 0 else 1 }
    }
}
