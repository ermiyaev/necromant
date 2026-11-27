package ru.necromant.print

import java.net.Inet4Address
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.NetworkInterface
import java.net.Socket
import java.net.URL
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

/**
 * Look for the printer behind a router: every address of this /24 is asked
 * whether its port 9100 answers the CAPT status request. An ordinary network
 * printer stays silent here, so only a printer this app can actually drive is
 * ever offered. Nothing is written to the settings: the person taps a result.
 */
object LanScan {
    fun start(onFound: (host: String, name: String?) -> Unit, onDone: () -> Unit) {
        Thread {
            val prefix = prefix()
            if (prefix == null) {
                onDone()
                return@Thread
            }
            val pool = Executors.newFixedThreadPool(32)
            for (last in 1..254) {
                pool.execute {
                    val host = "$prefix$last"
                    if (!speaksCapt(host)) return@execute
                    onFound(host, name(host))
                }
            }
            pool.shutdown()
            pool.awaitTermination(45, TimeUnit.SECONDS)
            onDone()
        }.start()
    }

    /** The first three octets of this Wi-Fi/Ethernet address, or null. */
    private fun prefix(): String? {
        for (iface in NetworkInterface.getNetworkInterfaces()) {
            if (!iface.isUp || iface.isLoopback) continue
            for (addr in iface.inetAddresses) {
                if (addr is Inet4Address && addr.isSiteLocalAddress) {
                    val b = addr.address
                    return "${b[0].toInt() and 0xff}.${b[1].toInt() and 0xff}.${b[2].toInt() and 0xff}."
                }
            }
        }
        return null
    }

    /**
     * Only a TCP connection is made: not a byte is written. Sending the CAPT
     * status request to every address woke other printers in the network (a
     * Samsung in the same flat) and made them print a page of junk.
     */
    private fun speaksCapt(host: String): Boolean = try {
        Socket().use { socket ->
            socket.connect(InetSocketAddress(host, 9100), 260)
            true
        }
    } catch (e: Exception) {
        false
    }

    /**
     * A human name, best effort: reverse DNS, then the title of the device's
     * own web page (routers usually show the model there). Null is fine.
     */
    private fun name(host: String): String? {
        val dns = runCatching { InetAddress.getByName(host).canonicalHostName }.getOrNull()
        if (!dns.isNullOrBlank() && dns != host) return dns
        return runCatching {
            val connection = URL("http://$host/").openConnection()
            connection.connectTimeout = 700
            connection.readTimeout = 700
            val html = connection.getInputStream().bufferedReader().use { it.readText().take(30_000) }
            Regex("<title[^>]*>(.*?)</title>", RegexOption.IGNORE_CASE)
                .find(html)
                ?.groupValues
                ?.get(1)
                ?.replace(Regex("\\s+"), " ")
                ?.trim()
                ?.take(48)
        }.getOrNull()?.takeIf { it.isNotBlank() }
    }
}
