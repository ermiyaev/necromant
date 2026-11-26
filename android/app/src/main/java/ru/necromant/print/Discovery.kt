package ru.necromant.print

import android.content.Context
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import java.util.concurrent.CopyOnWriteArrayList

/**
 * Finds «Некромант» in the local network. The desktop capsule advertises itself
 * as an IPP printer with `ty=Necromant` in its TXT record, so the phone does not
 * need to know any address in advance.
 */
class Discovery(context: Context) {
    data class Found(
        val host: String,
        val port: Int,
        val name: String,
        /** The capsule has the printer on its cable and can print for the phone. */
        val printer: Boolean = false,
    )

    private val nsd = context.applicationContext
        .getSystemService(Context.NSD_SERVICE) as NsdManager
    private val seen = CopyOnWriteArrayList<Found>()
    private var listener: NsdManager.DiscoveryListener? = null
    private val resolving = CopyOnWriteArrayList<String>()

    fun start(onFound: (Found) -> Unit) {
        stop()
        val discovery = object : NsdManager.DiscoveryListener {
            override fun onDiscoveryStarted(serviceType: String) {}
            override fun onStartDiscoveryFailed(serviceType: String, errorCode: Int) {}
            override fun onStopDiscoveryFailed(serviceType: String, errorCode: Int) {}
            override fun onDiscoveryStopped(serviceType: String) {}
            override fun onServiceLost(serviceInfo: NsdServiceInfo) {}

            override fun onServiceFound(serviceInfo: NsdServiceInfo) {
                val key = serviceInfo.serviceName
                if (resolving.contains(key)) return
                resolving.add(key)
                try {
                    nsd.resolveService(serviceInfo, object : NsdManager.ResolveListener {
                        override fun onResolveFailed(si: NsdServiceInfo, errorCode: Int) {
                            resolving.remove(key)
                        }

                        override fun onServiceResolved(si: NsdServiceInfo) {
                            resolving.remove(key)
                            val attrs = si.attributes ?: return
                            val type = attrs["ty"]?.toString(Charsets.UTF_8) ?: return
                            if (type != "Necromant") return
                            val host = si.host?.hostAddress ?: return
                            val name = attrs["name"]?.toString(Charsets.UTF_8) ?: "Necromant"
                            val printer = attrs["printer"]?.toString(Charsets.UTF_8) == "1"
                            val found = Found(host, si.port, name, printer)
                            if (seen.none { it.host == found.host && it.port == found.port }) {
                                seen.add(found)
                                onFound(found)
                            }
                        }
                    })
                } catch (_: Exception) {
                    resolving.remove(key)
                }
            }
        }
        listener = discovery
        try {
            nsd.discoverServices("_ipp._tcp", NsdManager.PROTOCOL_DNS_SD, discovery)
        } catch (_: Exception) {
        }
    }

    fun stop() {
        listener?.let {
            try {
                nsd.stopServiceDiscovery(it)
            } catch (_: Exception) {
            }
        }
        listener = null
        seen.clear()
        resolving.clear()
    }
}
