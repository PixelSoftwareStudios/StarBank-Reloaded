import java.io.IOException;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.Proxy;
import java.net.ServerSocket;
import java.net.Socket;
import java.rmi.server.RMISocketFactory;

/** Restricts the pinned local TLC fingerprint transport to IPv4 loopback. */
public final class StarbankTlcLoopback {
    static final String HOST = "127.0.0.1";
    static final String BOUND_MARKER = "Starbank TLC RMI bound: 127.0.0.1";
    private static final int BACKLOG = 5;
    private static final int CONNECT_TIMEOUT_MS = 5_000;

    private StarbankTlcLoopback() {}

    static LoopbackFactory install() throws IOException {
        // Set the advertised address before initializing the RMI factory/export path.
        System.setProperty("java.rmi.server.hostname", HOST);
        LoopbackFactory factory = new LoopbackFactory();
        RMISocketFactory.setSocketFactory(factory);
        if (RMISocketFactory.getSocketFactory() != factory) {
            throw new IOException("Loopback RMI factory was not installed");
        }
        return factory;
    }

    public static void main(String[] args) throws Exception {
        install();
        // First active use of TLC occurs only after the global factory is installed.
        tlc2.TLC.main(args);
    }

    static final class LoopbackFactory extends RMISocketFactory {
        private final InetAddress address;
        private int serverCount;
        private int clientCount;

        LoopbackFactory() throws IOException {
            address = InetAddress.getByAddress(new byte[] {127, 0, 0, 1});
        }

        @Override
        public Socket createSocket(String host, int port) throws IOException {
            // Reject before address resolution, socket construction or connection.
            if (!HOST.equals(host)) {
                throw new IOException("RMI target must be the literal IPv4 loopback address");
            }
            Socket socket = new Socket(Proxy.NO_PROXY);
            try {
                socket.connect(new InetSocketAddress(address, port), CONNECT_TIMEOUT_MS);
                if (!address.equals(socket.getInetAddress())) {
                    throw new IOException("RMI client connected outside IPv4 loopback");
                }
                synchronized (this) {
                    clientCount++;
                }
                return socket;
            } catch (IOException | RuntimeException failure) {
                try {
                    socket.close();
                } catch (IOException closeFailure) {
                    failure.addSuppressed(closeFailure);
                }
                throw failure;
            }
        }

        @Override
        public ServerSocket createServerSocket(int port) throws IOException {
            ServerSocket socket = new ServerSocket(port, BACKLOG, address);
            if (!address.equals(socket.getInetAddress()) || socket.getInetAddress().isAnyLocalAddress()) {
                socket.close();
                throw new IOException("RMI server did not bind exclusively to IPv4 loopback");
            }
            synchronized (this) {
                serverCount++;
            }
            System.out.println(BOUND_MARKER + ":" + socket.getLocalPort());
            return socket;
        }

        synchronized int serverCount() {
            return serverCount;
        }

        synchronized int clientCount() {
            return clientCount;
        }
    }
}
