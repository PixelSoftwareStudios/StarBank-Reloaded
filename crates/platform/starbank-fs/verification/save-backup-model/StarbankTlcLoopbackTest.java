import java.io.IOException;
import java.net.Proxy;
import java.net.ProxySelector;
import java.net.SocketAddress;
import java.net.URI;
import java.rmi.Remote;
import java.rmi.RemoteException;
import java.rmi.server.RemoteServer;
import java.rmi.server.ServerNotActiveException;
import java.rmi.server.UnicastRemoteObject;
import java.util.List;

/** Dependency-free transport test; uses a stub invocation rather than a local call. */
public final class StarbankTlcLoopbackTest {
    private StarbankTlcLoopbackTest() {}

    public interface Probe extends Remote {
        String caller() throws RemoteException;
    }

    private static final class ProbeImpl implements Probe {
        @Override
        public String caller() throws RemoteException {
            try {
                return RemoteServer.getClientHost();
            } catch (ServerNotActiveException failure) {
                throw new RemoteException("Probe was not invoked through RMI transport", failure);
            }
        }
    }

    public static void main(String[] args) throws Exception {
        ProxySelector previous = ProxySelector.getDefault();
        ProxySelector.setDefault(new ProxySelector() {
            @Override
            public List<Proxy> select(URI target) {
                throw new AssertionError("Loopback transport consulted the default proxy selector");
            }

            @Override
            public void connectFailed(URI target, SocketAddress address, IOException failure) {
                throw new AssertionError("Loopback transport attempted a proxy connection", failure);
            }
        });
        try {
            checkTransport();
        } finally {
            ProxySelector.setDefault(previous);
        }
    }

    private static void checkTransport() throws Exception {
        StarbankTlcLoopback.LoopbackFactory factory = StarbankTlcLoopback.install();
        ProbeImpl implementation = new ProbeImpl();
        Probe stub = (Probe) UnicastRemoteObject.exportObject(implementation, 0);
        try {
            if (stub == implementation || !StarbankTlcLoopback.HOST.equals(stub.caller())
                    || factory.serverCount() < 1 || factory.clientCount() < 1) {
                throw new AssertionError("RMI probe did not traverse observed loopback server and client sockets");
            }
            int clients = factory.clientCount();
            String[] rejected = {null, "", "localhost", "example.invalid", "192.0.2.1",
                "0.0.0.0", "127.0.0.2", "127.1", "127.000.000.001", "::1", "[::1]"};
            for (String host : rejected) {
                try {
                    factory.createSocket(host, 0);
                    throw new AssertionError("Accepted forbidden RMI target: " + host);
                } catch (IOException expected) {
                    if (!"RMI target must be the literal IPv4 loopback address".equals(expected.getMessage())) {
                        throw new AssertionError("Target was not rejected before socket construction", expected);
                    }
                }
            }
            if (factory.clientCount() != clients) {
                throw new AssertionError("Rejected targets created a client connection");
            }
            try {
                StarbankTlcLoopback.install();
                throw new AssertionError("A second global RMI factory installation succeeded");
            } catch (IOException expected) {
                // The original factory remains installed; there is no default-factory fallback.
            }
            System.out.println("Starbank TLC loopback self-test passed (observed RMI server and client route)");
        } finally {
            if (!UnicastRemoteObject.unexportObject(implementation, true)) {
                throw new AssertionError("RMI probe was not unexported");
            }
        }
    }
}
