package com.dikaofcx.dcode;

import java.io.IOException;
import java.net.ConnectException;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.net.SocketAddress;
import java.net.UnknownHostException;
import java.util.ArrayList;
import java.util.List;
import javax.net.SocketFactory;
import javax.net.ssl.HandshakeCompletedListener;
import javax.net.ssl.SSLParameters;
import javax.net.ssl.SSLSession;
import javax.net.ssl.SSLSocket;
import javax.net.ssl.SSLSocketFactory;

public final class PinnedHttpsSocketFactoryTest {
    public static void main(String[] args) throws Exception {
        InetAddress first = ipv4(8, 8, 8, 8);
        InetAddress second = ipv4(1, 1, 1, 1);
        RecordingPlainSocketFactory plain = new RecordingPlainSocketFactory(first);
        RecordingTlsSocketFactory tls = new RecordingTlsSocketFactory();
        PinnedHttpsSocketFactory factory = new PinnedHttpsSocketFactory(
                "images.example", 443, new InetAddress[] {first, second}, 800, 1_200,
                plain, tls);

        Socket connected = factory.createSocket("images.example", 443);
        check(connected instanceof SSLSocket, "pinned transport should return a TLS socket");
        check(plain.attemptedAddresses.size() == 2,
                "connection failures may retry only the next vetted address");
        check(sameAddress(plain.attemptedAddresses.get(0), first),
                "first connection attempt should use the first vetted address");
        check(sameAddress(plain.attemptedAddresses.get(1), second),
                "fallback connection should use the second vetted address");
        check(plain.connectTimeouts.size() == 2
                        && plain.connectTimeouts.get(0) == 800
                        && plain.connectTimeouts.get(1) == 800,
                "every pinned connect attempt should retain the configured timeout");
        check(sameAddress(tls.layeredSocket.getInetAddress(), second),
                "the TLS socket must wrap the exact vetted peer address");
        check("images.example".equals(tls.peerHost),
                "TLS must receive the original hostname, not the pinned IP");
        check(tls.peerPort == 443, "TLS should retain the original HTTPS port");
        check("HTTPS".equals(tls.layeredSocket.getSSLParameters()
                        .getEndpointIdentificationAlgorithm()),
                "TLS endpoint identification should remain enabled for HTTPS");
        check(tls.layeredSocket.timeout == 1_200,
                "the read timeout should be applied to the TLS socket");

        int attemptsBeforeMismatch = plain.attemptedAddresses.size();
        expectIOException(() -> factory.createSocket("other.example", 443),
                "a different hostname must not use this pin set");
        check(plain.attemptedAddresses.size() == attemptsBeforeMismatch,
                "hostname mismatch should be rejected before opening a socket");
        expectIOException(factory::createSocket,
                "an unqualified socket request must not bypass destination pinning");

        InetAddress publicV6 = ipv6("2606:4700:4700::1111");
        RecordingTlsSocketFactory ipv6Tls = new RecordingTlsSocketFactory();
        PinnedHttpsSocketFactory ipv6Factory = new PinnedHttpsSocketFactory(
                "[2606:4700:4700::1111]", 443, new InetAddress[] {publicV6}, 800, 1_200,
                new RecordingPlainSocketFactory(null), ipv6Tls);
        ipv6Factory.createSocket("[2606:4700:4700::1111]", 443);
        check("2606:4700:4700::1111".equals(ipv6Tls.peerHost),
                "brackets required by URL syntax must not be passed as the TLS peer hostname");

        boolean rejectedPrivatePin = false;
        try {
            new PinnedHttpsSocketFactory("images.example", 443,
                    new InetAddress[] {ipv4(192, 168, 1, 2)}, 800, 1_200, plain, tls);
        } catch (IllegalArgumentException expected) {
            rejectedPrivatePin = true;
        }
        check(rejectedPrivatePin, "the socket factory must independently reject private pins");

        System.out.println("Pinned HTTPS socket transport tests passed");
    }

    private static InetAddress ipv4(int first, int second, int third, int fourth) {
        try {
            return InetAddress.getByAddress(new byte[] {
                    (byte) first, (byte) second, (byte) third, (byte) fourth});
        } catch (UnknownHostException impossible) {
            throw new AssertionError(impossible);
        }
    }

    private static InetAddress ipv6(String literal) {
        try {
            return InetAddress.getByName(literal);
        } catch (UnknownHostException invalidTestLiteral) {
            throw new AssertionError(invalidTestLiteral);
        }
    }

    private static boolean sameAddress(InetAddress left, InetAddress right) {
        return left != null && right != null
                && java.util.Arrays.equals(left.getAddress(), right.getAddress());
    }

    private static void expectIOException(ThrowingRunnable action, String message) throws Exception {
        boolean rejected = false;
        try {
            action.run();
        } catch (IOException expected) {
            rejected = true;
        }
        check(rejected, message);
    }

    private static void check(boolean condition, String message) {
        if (!condition) throw new AssertionError(message);
    }

    private interface ThrowingRunnable {
        void run() throws Exception;
    }

    private static final class RecordingPlainSocketFactory extends SocketFactory {
        final List<InetAddress> attemptedAddresses = new ArrayList<>();
        final List<Integer> connectTimeouts = new ArrayList<>();
        final InetAddress failAddress;

        RecordingPlainSocketFactory(InetAddress failAddress) {
            this.failAddress = failAddress;
        }

        @Override
        public Socket createSocket() {
            return new RecordingSocket(this);
        }

        @Override public Socket createSocket(String host, int port) throws IOException {
            throw new IOException("unexpected hostname socket request");
        }
        @Override public Socket createSocket(String host, int port, InetAddress local, int localPort)
                throws IOException {
            throw new IOException("unexpected hostname socket request");
        }
        @Override public Socket createSocket(InetAddress address, int port) throws IOException {
            throw new IOException("unexpected address socket request");
        }
        @Override public Socket createSocket(
                InetAddress address, int port, InetAddress local, int localPort) throws IOException {
            throw new IOException("unexpected address socket request");
        }
    }

    private static final class RecordingSocket extends Socket {
        private final RecordingPlainSocketFactory owner;
        private InetAddress peer;
        private int peerPort;
        private boolean connected;

        RecordingSocket(RecordingPlainSocketFactory owner) {
            this.owner = owner;
        }

        @Override
        public void connect(SocketAddress endpoint, int timeout) throws IOException {
            InetSocketAddress target = (InetSocketAddress) endpoint;
            peer = target.getAddress();
            peerPort = target.getPort();
            owner.attemptedAddresses.add(peer);
            owner.connectTimeouts.add(timeout);
            if (sameAddress(peer, owner.failAddress)) throw new ConnectException("synthetic failure");
            connected = true;
        }

        @Override
        public boolean isConnected() {
            return connected;
        }

        @Override
        public InetAddress getInetAddress() {
            return peer;
        }

        @Override
        public int getPort() {
            return peerPort;
        }

        @Override
        public void close() {
            connected = false;
        }
    }

    private static final class RecordingTlsSocketFactory extends SSLSocketFactory {
        String peerHost;
        int peerPort;
        Socket rawSocket;
        RecordingSslSocket layeredSocket;

        @Override
        public String[] getDefaultCipherSuites() {
            return new String[0];
        }

        @Override
        public String[] getSupportedCipherSuites() {
            return new String[0];
        }

        @Override public Socket createSocket() throws IOException {
            throw new IOException("unexpected unpinned TLS socket request");
        }
        @Override public Socket createSocket(String host, int port) throws IOException {
            throw new IOException("unexpected hostname TLS socket request");
        }
        @Override public Socket createSocket(String host, int port, InetAddress local, int localPort)
                throws IOException {
            throw new IOException("unexpected hostname TLS socket request");
        }
        @Override public Socket createSocket(InetAddress address, int port) throws IOException {
            throw new IOException("unexpected address TLS socket request");
        }
        @Override public Socket createSocket(
                InetAddress address, int port, InetAddress local, int localPort) throws IOException {
            throw new IOException("unexpected address TLS socket request");
        }

        @Override
        public Socket createSocket(
                Socket socket, String host, int port, boolean autoClose) {
            rawSocket = socket;
            peerHost = host;
            peerPort = port;
            layeredSocket = new RecordingSslSocket(socket.getInetAddress(), socket.getPort());
            return layeredSocket;
        }
    }

    private static final class RecordingSslSocket extends SSLSocket {
        private final InetAddress peer;
        private final int peerPort;
        private SSLParameters parameters = new SSLParameters();
        private int timeout;

        RecordingSslSocket(InetAddress peer, int peerPort) {
            this.peer = peer;
            this.peerPort = peerPort;
        }

        @Override public String[] getSupportedCipherSuites() { return new String[0]; }
        @Override public String[] getEnabledCipherSuites() { return new String[0]; }
        @Override public void setEnabledCipherSuites(String[] suites) {}
        @Override public String[] getSupportedProtocols() { return new String[0]; }
        @Override public String[] getEnabledProtocols() { return new String[0]; }
        @Override public void setEnabledProtocols(String[] protocols) {}
        @Override public SSLSession getSession() { return null; }
        @Override public void addHandshakeCompletedListener(HandshakeCompletedListener listener) {}
        @Override public void removeHandshakeCompletedListener(HandshakeCompletedListener listener) {}
        @Override public void startHandshake() {}
        @Override public void setUseClientMode(boolean mode) {}
        @Override public boolean getUseClientMode() { return true; }
        @Override public void setNeedClientAuth(boolean need) {}
        @Override public boolean getNeedClientAuth() { return false; }
        @Override public void setWantClientAuth(boolean want) {}
        @Override public boolean getWantClientAuth() { return false; }
        @Override public void setEnableSessionCreation(boolean flag) {}
        @Override public boolean getEnableSessionCreation() { return true; }
        @Override public SSLParameters getSSLParameters() { return parameters; }
        @Override public void setSSLParameters(SSLParameters parameters) { this.parameters = parameters; }
        @Override public void setSoTimeout(int timeout) { this.timeout = timeout; }
        @Override public InetAddress getInetAddress() { return peer; }
        @Override public int getPort() { return peerPort; }
    }
}
