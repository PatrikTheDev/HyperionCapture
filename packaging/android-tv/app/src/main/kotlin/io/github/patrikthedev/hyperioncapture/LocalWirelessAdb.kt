package io.github.patrikthedev.hyperioncapture

import android.content.Context
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.os.Build
import android.os.SystemClock
import android.util.Log
import io.github.muntashirakon.adb.AdbConnection
import org.bouncycastle.cert.jcajce.JcaX509CertificateConverter
import org.bouncycastle.cert.jcajce.JcaX509v3CertificateBuilder
import org.bouncycastle.operator.jcajce.JcaContentSignerBuilder
import org.bouncycastle.util.io.pem.PemReader
import java.io.File
import java.math.BigInteger
import java.net.NetworkInterface
import java.net.InetSocketAddress
import java.net.Socket
import java.security.KeyFactory
import java.security.interfaces.RSAPrivateCrtKey
import java.security.spec.PKCS8EncodedKeySpec
import java.security.spec.RSAPublicKeySpec
import java.util.Date
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import java.util.concurrent.FutureTask
import javax.security.auth.x500.X500Principal

/** Only use the TV's loopback, never the host supplied by a network advertisement. */
internal object LocalWirelessAdb {
    private const val HOST = "127.0.0.1"
    private const val TYPE = "_adb-tls-connect._tcp."

    @Suppress("DEPRECATION") // resolveService is available across minSdk 30 through Android 14.
    fun findPort(context: Context): Int? {
        val nsd = context.getSystemService(NsdManager::class.java)
        val found = LinkedBlockingQueue<NsdServiceInfo>(32)
        val listener = object : NsdManager.DiscoveryListener {
            override fun onServiceFound(service: NsdServiceInfo) { found.offer(service) }
            override fun onServiceLost(service: NsdServiceInfo) = Unit
            override fun onStartDiscoveryFailed(type: String, error: Int) = Unit
            override fun onStopDiscoveryFailed(type: String, error: Int) = Unit
            override fun onDiscoveryStarted(type: String) = Unit
            override fun onDiscoveryStopped(type: String) = Unit
        }
        nsd.discoverServices(TYPE, NsdManager.PROTOCOL_DNS_SD, listener)
        try {
            val deadline = SystemClock.elapsedRealtime() + 15_000
            while (SystemClock.elapsedRealtime() < deadline) {
                val info = found.poll(deadline - SystemClock.elapsedRealtime(), TimeUnit.MILLISECONDS) ?: break
                val result = LinkedBlockingQueue<Int>(1)
                nsd.resolveService(info, object : NsdManager.ResolveListener {
                    override fun onResolveFailed(service: NsdServiceInfo, error: Int) { result.offer(0) }
                    override fun onServiceResolved(service: NsdServiceInfo) {
                        val local = runCatching {
                            val host = service.host
                            host != null && !host.isLoopbackAddress && NetworkInterface.getByInetAddress(host) != null
                        }.getOrDefault(false)
                        result.offer(if (RecoveryPolicy.localPort(service.port, local)) service.port else 0)
                    }
                })
                val port = result.poll(3, TimeUnit.SECONDS) ?: continue
                if (port != 0) return port
            }
            Log.w("CaptureBoot", "Timed out discovering wireless ADB on a local interface")
            return null
        } finally {
            runCatching { nsd.stopServiceDiscovery(listener) }
        }
    }

    // Dadb stores a PKCS#8 PEM. Wrap the same approved key in a short-lived client
    // certificate for Android's wireless ADB TLS transport. No pairing or key export.
    private fun connection(port: Int, pem: File): AdbConnection {
        val factory = KeyFactory.getInstance("RSA")
        val key = PemReader(pem.reader()).use { reader ->
            val bytes = reader.readPemObject().content
            try {
                factory.generatePrivate(PKCS8EncodedKeySpec(bytes)) as RSAPrivateCrtKey
            } finally {
                bytes.fill(0)
            }
        }
        val publicKey = factory.generatePublic(RSAPublicKeySpec(key.modulus, key.publicExponent))
        val subject = X500Principal("CN=Hyperion Capture")
        val now = System.currentTimeMillis()
        val builder = JcaX509v3CertificateBuilder(
            subject, BigInteger.valueOf(now), Date(now - 60_000), Date(now + 86_400_000), subject, publicKey,
        )
        val certificate = JcaX509CertificateConverter().getCertificate(
            builder.build(JcaContentSignerBuilder("SHA256withRSA").build(key)),
        )
        return AdbConnection.create(HOST, port, key, certificate, Build.VERSION.SDK_INT)
    }

    private fun listening() = runCatching {
        Socket().use { it.connect(InetSocketAddress(HOST, 5555), 500) }
    }.isSuccess

    fun authenticate(port: Int, pem: File, restore: Boolean) {
        if (restore && listening()) return
        val task = FutureTask {
            connection(port, pem).use { adb ->
                check(adb.connect(5, TimeUnit.SECONDS, true))
                if (restore && !Thread.currentThread().isInterrupted && !listening()) {
                    // adbd restarts its own transport and can close this stream before replying.
                    runCatching { adb.open("tcpip:5555").use { it.openInputStream().read() } }
                }
            }
        }
        Thread(task, "capture-local-adb").apply { isDaemon = true }.start()
        try {
            task.get(10, TimeUnit.SECONDS)
        } finally {
            task.cancel(true)
        }
        if (!restore) return
        repeat(10) {
            if (listening()) return
            Thread.sleep(300)
        }
        error("Local ADB did not return on port 5555")
    }
}
