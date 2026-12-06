package main

import (
	"bytes"
	"crypto/tls"
	"crypto/x509"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"testing"
	"time"
)

func TestPublicSharePreservesAuthenticationAndRestrictsWrites(t *testing.T) {
	backend := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if strings.Contains(r.Header.Get("X-Forwarded-For"), "forged") {
			t.Error("forwarded a spoofed address")
		}
		if user, pass, ok := r.BasicAuth(); !ok || user != "guest" || pass != "test" {
			w.WriteHeader(http.StatusUnauthorized)
			return
		}
		w.WriteHeader(http.StatusOK)
	}))
	defer backend.Close()
	target, err := url.Parse(backend.URL)
	if err != nil {
		t.Fatal(err)
	}
	proxy, err := sharingProxy(target, "")
	if err != nil {
		t.Fatal(err)
	}
	for _, tc := range []struct {
		method, path string
		withAuth     bool
		expected     int
	}{
		{"GET", "/books/", false, 401},
		{"GET", "/books/", true, 200},
		{"GET", "/.miniwebdav-library.js", true, 200},
		{"PUT", "/books/upload", true, 405},
		{"GET", "/%2etransfer/token/", true, 404},
	} {
		request := httptest.NewRequest(tc.method, tc.path, nil)
		request.Header.Set("X-Forwarded-For", "forged")
		if tc.withAuth {
			request.SetBasicAuth("guest", "test")
		}
		recorder := httptest.NewRecorder()
		proxy.ServeHTTP(recorder, request)
		if recorder.Code != tc.expected {
			t.Errorf("%s %s: got %v, want %v", tc.method, tc.path, recorder.Code, tc.expected)
		}
	}
}

func TestFunnelProxyServesRangesOverHTTP1AndHTTP2(t *testing.T) {
	data := bytes.Repeat([]byte("Tranferit byte-range fixture\n"), 32*1024)
	backend := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		http.ServeContent(w, r, "fixture.bin", time.Time{}, bytes.NewReader(data))
	}))
	defer backend.Close()
	target, err := url.Parse(backend.URL)
	if err != nil {
		t.Fatal(err)
	}
	proxy, err := sharingProxy(target, "")
	if err != nil {
		t.Fatal(err)
	}

	fixture := httptest.NewTLSServer(http.NotFoundHandler())
	certificate := fixture.TLS.Certificates[0]
	roots := x509.NewCertPool()
	roots.AddCert(fixture.Certificate())
	fixture.Close()
	server := funnelHTTPServer(proxy, func(*tls.ClientHelloInfo) (*tls.Certificate, error) {
		return &certificate, nil
	})
	t.Cleanup(func() { _ = server.Close() })
	tcp, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	go server.Serve(tls.NewListener(tcp, server.TLSConfig))

	const first, last = 12345, 312500
	for _, http2 := range []bool{false, true} {
		major := 1
		if http2 {
			major = 2
		}
		t.Run(fmt.Sprintf("HTTP%d", major), func(t *testing.T) {
			protocols := new(http.Protocols)
			protocols.SetHTTP1(true)
			protocols.SetHTTP2(http2)
			transport := &http.Transport{
				Protocols:       protocols,
				TLSClientConfig: &tls.Config{RootCAs: roots},
			}
			defer transport.CloseIdleConnections()
			client := &http.Client{Transport: transport, Timeout: 5 * time.Second}
			req, err := http.NewRequest("GET", "https://"+tcp.Addr().String()+"/fixture.bin", nil)
			if err != nil {
				t.Fatal(err)
			}
			req.Header.Set("Range", fmt.Sprintf("bytes=%d-%d", first, last))
			response, err := client.Do(req)
			if err != nil {
				t.Fatal(err)
			}
			defer response.Body.Close()
			if response.ProtoMajor != major || response.StatusCode != http.StatusPartialContent {
				t.Fatalf("unexpected response: %s %s", response.Proto, response.Status)
			}
			if want := fmt.Sprintf("bytes %d-%d/%d", first, last, len(data)); response.Header.Get("Content-Range") != want {
				t.Fatalf("Content-Range = %q, want %q", response.Header.Get("Content-Range"), want)
			}
			body, err := io.ReadAll(response.Body)
			if err != nil || !bytes.Equal(body, data[first:last+1]) {
				t.Fatalf("incorrect range body: length=%d error=%v", len(body), err)
			}
		})
	}
}
