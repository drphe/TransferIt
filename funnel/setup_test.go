package main

import (
	"context"
	"net/netip"
	"reflect"
	"testing"
	"time"

	"tailscale.com/ipn/ipnstate"
	"tailscale.com/tailcfg"
	"tailscale.com/tailcfg/nodecap"
)

type setupStub struct {
	states  []*ipnstate.Status
	feature *tailcfg.QueryFeatureResponse
	index   int
	queries int
}

func (s *setupStub) StatusWithoutPeers(context.Context) (*ipnstate.Status, error) {
	status := s.states[s.index]
	if s.index+1 < len(s.states) {
		s.index++
	}
	return status, nil
}

func (s *setupStub) StartLoginInteractive(context.Context) error { return nil }

func (s *setupStub) QueryFeature(_ context.Context, feature string) (*tailcfg.QueryFeatureResponse, error) {
	if feature == "funnel" {
		s.queries++
	}
	return s.feature, nil
}

func running(domains []string, caps ...nodecap.Cap) *ipnstate.Status {
	capMap := make(tailcfg.NodeCapMap)
	for _, capability := range caps {
		capMap[capability] = nil
	}
	return &ipnstate.Status{
		BackendState: "Running",
		Self:         &ipnstate.PeerStatus{CapMap: capMap},
		TailscaleIPs: []netip.Addr{netip.MustParseAddr("100.64.0.10")},
		CertDomains:  domains,
	}
}

func TestBrowserApprovalContinuesWithoutRestart(t *testing.T) {
	login := "https://login.tailscale.com/a/test"
	enable := "https://login.tailscale.com/admin/feature/funnel"
	domains := []string{"tranferit.demo.ts.net"}
	ready := running(domains, nodecap.HTTPS, nodecap.Funnel, nodecap.FunnelPorts+"?ports=8443,10000")
	missingPolicy := running(domains, nodecap.HTTPS)
	stub := &setupStub{
		states: []*ipnstate.Status{
			{BackendState: "NeedsLogin", AuthURL: login},
			{BackendState: "NeedsMachineAuth"},
			missingPolicy,
			missingPolicy,
			running(nil, nodecap.HTTPS, nodecap.Funnel),
			ready,
		},
		feature: &tailcfg.QueryFeatureResponse{URL: enable, Text: "Approve Funnel", ShouldWait: true},
	}
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()
	var notices []event
	status, port, err := waitForFunnel(ctx, stub, time.Millisecond, func(current event) {
		notices = append(notices, current)
	})
	if err != nil || status != ready || port != 8443 {
		t.Fatalf("status=%p port=%d err=%v", status, port, err)
	}
	expected := []event{
		{Kind: "login", Value: login},
		{Kind: "setup", Code: "device", Link: admin + "machines"},
		{Kind: "setup", Code: "policy", Value: "Approve Funnel", Link: enable},
		{Kind: "setup", Code: "domain", Link: admin + "dns"},
		{Kind: "starting"},
	}
	if stub.queries != 1 || !reflect.DeepEqual(notices, expected) {
		t.Fatalf("queried %d times and sent %#v", stub.queries, notices)
	}
}

func TestAlreadySignedInWaitsForHTTPSAndUsesDefaultPort(t *testing.T) {
	domains := []string{"tranferit.demo.ts.net"}
	stub := &setupStub{states: []*ipnstate.Status{
		running(nil),
		running(domains, nodecap.HTTPS, nodecap.Funnel, nodecap.FunnelPorts+"?ports=443,8443"),
	}}
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()
	var notices []event
	_, port, err := waitForFunnel(ctx, stub, time.Millisecond, func(current event) {
		notices = append(notices, current)
	})
	expected := []event{
		{Kind: "setup", Code: "https", Link: admin + "dns"},
		{Kind: "starting"},
	}
	if err != nil || port != 443 || !reflect.DeepEqual(notices, expected) {
		t.Fatalf("port=%d notices=%#v err=%v", port, notices, err)
	}
}
