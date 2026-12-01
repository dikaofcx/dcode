package com.dikaofcx.dcode;

import java.io.IOException;
import java.net.InetAddress;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.net.SocketAddress;
import java.util.Arrays;
import javax.net.SocketFactory;
import javax.net.ssl.SSLParameters;
import javax.net.ssl.SSLSocket;
import javax.net.ssl.SSLSocketFactory;

/** Connects HTTPS to vetted DNS answers without letting the TLS hostname become an IP. */
final class PinnedHttpsSocketFactory extends SSLSocketFactory {
    private final String expectedHost;
    private final int expectedPort;
    private final InetAddress[] pinnedAddresses;
    private final int connectTimeoutMillis;
    private final int readTimeoutMillis;
    private final SocketFactory plainSocketFactory;
    private final SSLSocketFactory tlsSocketFactory;

    PinnedHttpsSocketFactory(
            String host,
            int port,
            InetAddress[] addresses,
            int connectTimeoutMillis,
            int readTimeoutMillis) {
        this(host, port, addresses, connectTimeoutMillis, readTimeoutMillis,
                SocketFactory.getDefault(), (SSLSocketFactory) SSLSocketFactory.getDefault());
    }

    PinnedHttpsSocketFactory(
            String host,
            int port,
            InetAddress[] addresses,
            int connectTimeoutMillis,
            int readTimeoutMillis,
            SocketFactory plainSocketFactory,
            SSLSocketFactory tlsSocketFactory) {
        if (host == null || host.isEmpty() || port < 1 || port > 65_535
                || addresses == null || addresses.length == 0
                || addresses.length > MarkdownImagePolicy.MAX_DNS_ADDRESSES
                || connectTimeoutMillis <= 0 || readTimeoutMillis <= 0
                || plainSocketFactory == null || tlsSocketFactory == null) {
            throw new IllegalArgumentException("invalid pinned HTTPS socket configuration");
        }
        this.expectedHost = normalizePeerHost(host);
        this.expectedPort = port;
        this.pinnedAddresses = addresses.clone();
        for (InetAddress address : this.pinnedAddresses) {
            if (!MarkdownImagePolicy.isPublicAddress(address)) {
                throw new IllegalArgumentException("non-public HTTPS address pin");
            }
        }
        this.connectTimeoutMillis = connectTimeoutMillis;
        this.readTimeoutMillis = readTimeoutMillis;
        this.plainSocketFactory = plainSocketFactory;
        this.tlsSocketFactory = tlsSocketFactory;
    }

    @Override
    public String[] getDefaultCipherSuites() {
        return tlsSocketFactory.getDefaultCipherSuites();
    }

    @Override
    public String[] getSupportedCipherSuites() {
        return tlsSocketFactory.getSupportedCipherSuites();
    }

    @Override
    public Socket createSocket() throws IOException {
        throw new IOException("an HTTPS destination is required for address pinning");
    }

    @Override
    public Socket createSocket(String host, int port) throws IOException {
        requireExpectedPeer(host, port);
        return connectAndLayer(null, 0);
    }

    @Override
    public Socket createSocket(
            String host, int port, InetAddress localAddress, int localPort) throws IOException {
        requireExpectedPeer(host, port);
        return connectAndLayer(localAddress, localPort);
    }

    @Override
    public Socket createSocket(InetAddress address, int port) throws IOException {
        requirePinnedAddress(address, port);
        return connectAndLayer(address, null, 0);
    }

    @Override
    public Socket createSocket(
            InetAddress address, int port, InetAddress localAddress, int localPort)
            throws IOException {
        requirePinnedAddress(address, port);
        return connectAndLayer(address, localAddress, localPort);
    }

    @Override
    public Socket createSocket(Socket socket, String host, int port, boolean autoClose)
            throws IOException {
        requireExpectedPeer(host, port);
        if (socket == null) throw new IOException("missing HTTPS transport socket");
        if (socket.isConnected()) {
            if (socket.getPort() != port) {
                throw new IOException("HTTPS transport socket uses a different port");
            }
            requirePinnedAddress(socket.getInetAddress(), port);
            return layer(socket, autoClose);
        }
        IOException failure = null;
        for (InetAddress address : pinnedAddresses) {
            try {
                socket.connect(new InetSocketAddress(address, port), connectTimeoutMillis);
                return layer(socket, autoClose);
            } catch (IOException connectFailure) {
                failure = connectFailure;
                closeQuietly(socket);
                break;
            }
        }
        if (failure != null) throw failure;
        throw new IOException("no vetted HTTPS address available");
    }

    private Socket connectAndLayer(InetAddress localAddress, int localPort) throws IOException {
        IOException failure = null;
        for (InetAddress address : pinnedAddresses) {
            try {
                return connectAndLayer(address, localAddress, localPort);
            } catch (IOException connectFailure) {
                failure = connectFailure;
            }
        }
        if (failure != null) throw failure;
        throw new IOException("no vetted HTTPS address available");
    }

    private Socket connectAndLayer(InetAddress address, InetAddress localAddress, int localPort)
            throws IOException {
        Socket socket = plainSocketFactory.createSocket();
        try {
            if (localAddress != null || localPort > 0) {
                socket.bind(new InetSocketAddress(localAddress, localPort));
            }
            socket.connect(new InetSocketAddress(address, expectedPort), connectTimeoutMillis);
            return layer(socket, true);
        } catch (IOException | RuntimeException failure) {
            closeQuietly(socket);
            if (failure instanceof IOException) throw (IOException) failure;
            throw new IOException("could not create pinned HTTPS socket", failure);
        }
    }

    private Socket layer(Socket socket, boolean autoClose) throws IOException {
        try {
            Socket layered = tlsSocketFactory.createSocket(
                    socket, expectedHost, expectedPort, autoClose);
            if (!(layered instanceof SSLSocket)) {
                throw new IOException("TLS provider returned a non-SSL socket");
            }
            SSLSocket sslSocket = (SSLSocket) layered;
            sslSocket.setSoTimeout(readTimeoutMillis);
            SSLParameters parameters = sslSocket.getSSLParameters();
            parameters.setEndpointIdentificationAlgorithm("HTTPS");
            sslSocket.setSSLParameters(parameters);
            return sslSocket;
        } catch (IOException | RuntimeException failure) {
            if (autoClose) closeQuietly(socket);
            if (failure instanceof IOException) throw (IOException) failure;
            throw new IOException("could not configure pinned HTTPS TLS", failure);
        }
    }

    private void requireExpectedPeer(String host, int port) throws IOException {
        if (host == null || !expectedHost.equalsIgnoreCase(normalizePeerHost(host))
                || port != expectedPort) {
            throw new IOException("HTTPS destination does not match the vetted hostname");
        }
    }

    private static String normalizePeerHost(String host) {
        if (host != null && host.startsWith("[") && host.endsWith("]")) {
            return host.substring(1, host.length() - 1);
        }
        return host;
    }

    private void requirePinnedAddress(InetAddress address, int port) throws IOException {
        if (address == null || port != expectedPort || !MarkdownImagePolicy.isPublicAddress(address)) {
            throw new IOException("HTTPS destination is not a vetted public address");
        }
        for (InetAddress pinned : pinnedAddresses) {
            if (Arrays.equals(pinned.getAddress(), address.getAddress())) return;
        }
        throw new IOException("HTTPS destination is not among the vetted DNS answers");
    }

    private static void closeQuietly(Socket socket) {
        try {
            socket.close();
        } catch (IOException ignored) {
            // Best effort cleanup after a failed connection or TLS setup.
        }
    }
}
