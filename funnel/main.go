// The embedded helper owns the tsnet node and only proxies the sharing server
// on loopback. It stops when Tranferit closes its stdin pipe.
package main

import (
	"context"
	"crypto/tls"
	"crypto/x509"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/http/httputil"
	"net/netip"
	"net/url"
	"os"
	"strconv"
	"strings"
	"sync"
	"time"

	"tailscale.com/tsnet"
)

type event struct {
	Kind  string `json:"kind"`
	Value string `json:"value,omitempty"`
	IP    string `json:"ip,omitempty"`
	Code  string `json:"code,omitempty"`
	Link  string `json:"link,omitempty"`
}

var output sync.Mutex

func emit(e event) {
	output.Lock()
	defer output.Unlock()
	_ = json.NewEncoder(os.Stdout).Encode(e)
}

type copyBuffers struct {
	sync.Pool
}

func (p *copyBuffers) Get() []byte       { return p.Pool.Get().([]byte) }
func (p *copyBuffers) Put(buffer []byte) { p.Pool.Put(buffer) }

func funnelHTTPServer(handler http.Handler, getCertificate func(*tls.ClientHelloInfo) (*tls.Certificate, error)) *http.Server {
	return &http.Server{
		Handler:           handler,
		ReadHeaderTimeout: 10 * time.Second,
		IdleTimeout:       time.Minute,
		TLSConfig: &tls.Config{
			GetCertificate: getCertificate,
			MinVersion:     tls.VersionTLS12,
			NextProtos:     []string{"h2", "http/1.1"},
		},
	}
}

func sharingProxy(backend *url.URL, certPath string) (http.Handler, error) {
	transport := &http.Transport{
		DialContext:           (&net.Dialer{Timeout: 5 * time.Second}).DialContext,
		MaxIdleConns:          16,
		MaxIdleConnsPerHost:   16,
		IdleConnTimeout:       90 * time.Second,
		TLSHandshakeTimeout:   10 * time.Second,
		ResponseHeaderTimeout: 60 * time.Second,
	}
	if backend.Scheme == "https" {
		pem, err := os.ReadFile(certPath)
		if err != nil {
			return nil, err
		}
		roots := x509.NewCertPool()
		if !roots.AppendCertsFromPEM(pem) {
			return nil, errors.New("could not load Tranferit PEM")
		}
		transport.TLSClientConfig = &tls.Config{RootCAs: roots, MinVersion: tls.VersionTLS12}
	}
	proxy := httputil.NewSingleHostReverseProxy(backend)
	proxy.Transport = transport
	proxy.BufferPool = &copyBuffers{Pool: sync.Pool{
		New: func() any { return make([]byte, 128*1024) },
	}}
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if strings.HasPrefix(r.URL.Path, "/.transfer/") || r.URL.Path == "/.transfer.js" {
			http.NotFound(w, r)
			return
		}
		switch r.Method {
		case "GET", "HEAD", "OPTIONS", "PROPFIND":
		default:
			w.Header().Set("Allow", "GET, HEAD, OPTIONS, PROPFIND")
			http.Error(w, "Public shares are read-only", http.StatusMethodNotAllowed)
			return
		}
		// Ignore client-supplied forwarding information.
		r.Header.Del("Forwarded")
		r.Header.Del("X-Forwarded-For")
		proxy.ServeHTTP(w, r)
	}), nil
}

func run(ctx context.Context) error {
	if len(os.Args) != 5 {
		return errors.New("expected state directory, hostname, backend URL and PEM file")
	}
	dir, hostname, address, certificate := os.Args[1], os.Args[2], os.Args[3], os.Args[4]
	backend, err := url.Parse(address)
	if err != nil || backend.Hostname() != "127.0.0.1" ||
		(backend.Scheme != "http" && backend.Scheme != "https") {
		return errors.New("the backend must be a loopback HTTP or HTTPS server")
	}
	handler, err := sharingProxy(backend, certificate)
	if err != nil {
		return err
	}
	if err := os.MkdirAll(dir, 0700); err != nil {
		return err
	}
	node := &tsnet.Server{Dir: dir, Hostname: hostname, UserLogf: func(string, ...any) {}}
	defer node.Close()
	client, err := node.LocalClient()
	if err != nil {
		return err
	}
	status, port, err := waitForFunnel(ctx, client, 2*time.Second, emit)
	if err != nil {
		return err
	}
	portText := strconv.Itoa(int(port))
	server := funnelHTTPServer(handler, client.GetCertificate)
	listener, err := node.ListenFunnel("tcp", ":"+portText, tsnet.FunnelTLSConfig(server.TLSConfig))
	if err != nil {
		return fmt.Errorf("could not enable Funnel (check the tailnet Funnel policy): %w", err)
	}
	defer listener.Close()
	var ip netip.Addr
	for _, addr := range status.TailscaleIPs {
		if addr.Is4() {
			ip = addr
			break
		}
	}
	host := status.CertDomains[0]
	if port != 443 {
		host = net.JoinHostPort(host, portText)
	}
	emit(event{Kind: "ready", Value: "https://" + host + "/", IP: ip.String()})
	go func() {
		<-ctx.Done()
		_ = server.Close()
	}()
	if err := server.Serve(listener); !errors.Is(err, http.ErrServerClosed) {
		return err
	}
	return nil
}

func main() {
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	go func() {
		_, _ = io.Copy(io.Discard, os.Stdin)
		cancel()
	}()
	if err := run(ctx); err != nil && ctx.Err() == nil {
		emit(event{Kind: "error", Value: err.Error()})
		os.Exit(1)
	}
}
