package main

import (
	"net/http"
	"net/http/httptest"
	"net/url"
	"strings"
	"testing"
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
