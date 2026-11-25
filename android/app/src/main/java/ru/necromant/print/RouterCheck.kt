package ru.necromant.print

import java.net.ConnectException
import java.net.InetSocketAddress
import java.net.NoRouteToHostException
import java.net.Socket
import java.net.SocketTimeoutException
import java.net.UnknownHostException

/**
 * Whether a router's print server can carry CAPT to the printer and answers
 * back. CAPT is a conversation: the capsule asks the printer for status and
 * waits. A print server that only copies bytes towards the cable accepts the
 * request and stays silent — and the printer then prints nothing.
 */
object RouterCheck {
    enum class Result {
        /** The printer answered through the router: both directions work. */
        READY,

        /** The port is open but nothing came back: a one-way bridge. */
        ONE_WAY,

        /** Nothing listens on 9100: the print server is off or absent. */
        CLOSED,

        /** The router itself is unreachable: wrong address or another network. */
        NO_LINK,
    }

    fun run(host: String, port: Int = 9100): Result {
        val socket = Socket()
        try {
            socket.connect(InetSocketAddress(host, port), 1500)
        } catch (e: SocketTimeoutException) {
            socket.close()
            return Result.NO_LINK
        } catch (e: ConnectException) {
            socket.close()
            return Result.CLOSED
        } catch (e: UnknownHostException) {
            socket.close()
            return Result.NO_LINK
        } catch (e: NoRouteToHostException) {
            socket.close()
            return Result.NO_LINK
        } catch (e: Exception) {
            socket.close()
            return Result.NO_LINK
        }

        return try {
            socket.soTimeout = 2500
            socket.getOutputStream().apply {
                // 0xA0A0 with an empty payload: the status request of CAPT 1.
                write(byteArrayOf(0xA0.toByte(), 0xA0.toByte(), 4, 0))
                flush()
            }
            val head = ByteArray(4)
            var got = 0
            while (got < head.size) {
                val read = socket.getInputStream().read(head, got, head.size - got)
                if (read <= 0) break
                got += read
            }
            if (got >= 2 && head[0] == 0xA0.toByte() && head[1] == 0xA0.toByte()) {
                Result.READY
            } else {
                Result.ONE_WAY
            }
        } catch (e: SocketTimeoutException) {
            Result.ONE_WAY
        } catch (e: Exception) {
            Result.ONE_WAY
        } finally {
            socket.close()
        }
    }
}
