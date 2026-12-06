package main

import (
	"context"
	"fmt"
	"time"

	"tailscale.com/ipn"
	"tailscale.com/ipn/ipnstate"
	"tailscale.com/tailcfg"
	"tailscale.com/tailcfg/nodecap"
)

type setupClient interface {
	StatusWithoutPeers(context.Context) (*ipnstate.Status, error)
	StartLoginInteractive(context.Context) error
	QueryFeature(context.Context, string) (*tailcfg.QueryFeatureResponse, error)
}

const admin = "https://login.tailscale.com/admin/"

func funnelPort(st *ipnstate.Status) (uint16, event) {
	switch {
	case !st.Self.HasCap(nodecap.HTTPS):
		return 0, event{Kind: "setup", Code: "https", Link: admin + "dns"}
	case !st.Self.HasCap(nodecap.Funnel):
		return 0, event{Kind: "setup", Code: "policy", Link: admin + "acls"}
	case len(st.CertDomains) == 0:
		return 0, event{Kind: "setup", Code: "domain", Link: admin + "dns"}
	}
	for _, candidate := range []uint16{443, 8443, 10000} {
		if ipn.CheckFunnelPort(candidate, st.Self) == nil {
			return candidate, event{}
		}
	}
	return 0, event{Kind: "setup", Code: "port", Link: admin + "acls"}
}

// Login, device authorization and Funnel enablement are separate control-plane
// steps. Keep this node running while its owner approves a step in the browser.
func waitForFunnel(ctx context.Context, client setupClient, poll time.Duration, notify func(event)) (*ipnstate.Status, uint16, error) {
	ticker := time.NewTicker(poll)
	defer ticker.Stop()
	started := time.Now()
	var lastNotice event
	var lastIssue string
	var feature *tailcfg.QueryFeatureResponse
	var loginPolls int
	var needsAction bool
	var lastStatusError error
	update := func(e event) {
		if e != lastNotice {
			lastNotice = e
			notify(e)
		}
	}

	for {
		if err := ctx.Err(); err != nil {
			return nil, 0, err
		}
		statusCtx, cancel := context.WithTimeout(ctx, 8*time.Second)
		st, err := client.StatusWithoutPeers(statusCtx)
		cancel()
		if err != nil {
			lastStatusError = err
		} else {
			lastStatusError = nil
			switch {
			case st.BackendState == "NeedsMachineAuth":
				loginPolls = 0
				needsAction = true
				update(event{Kind: "setup", Code: "device", Link: admin + "machines"})
			case st.BackendState == "Running" && st.Self != nil && len(st.TailscaleIPs) > 0:
				loginPolls = 0
				port, issue := funnelPort(st)
				if port != 0 {
					update(event{Kind: "starting"})
					return st, port, nil
				}
				needsAction = true
				if issue.Code != lastIssue {
					lastIssue, feature = issue.Code, nil
					if issue.Code == "https" || issue.Code == "policy" {
						queryCtx, cancel := context.WithTimeout(ctx, 8*time.Second)
						feature, _ = client.QueryFeature(queryCtx, "funnel")
						cancel()
					}
				}
				if feature != nil && !feature.Complete {
					issue.Value = feature.Text
					if feature.URL != "" {
						issue.Link = feature.URL
					}
				}
				update(issue)
			case st.AuthURL != "":
				loginPolls = 0
				needsAction = true
				update(event{Kind: "login", Value: st.AuthURL})
			case st.BackendState == "NeedsLogin":
				// tsnet starts interactive login automatically. Request it
				// once if the control plane still has not supplied a URL.
				loginPolls++
				if loginPolls == 4 {
					loginCtx, cancel := context.WithTimeout(ctx, 5*time.Second)
					_ = client.StartLoginInteractive(loginCtx)
					cancel()
				}
			default:
				loginPolls = 0
			}
		}

		if !needsAction && time.Since(started) >= 4*time.Minute {
			if lastStatusError != nil {
				return nil, 0, fmt.Errorf("could not connect to Tailscale: %w", lastStatusError)
			}
			return nil, 0, fmt.Errorf("Tailscale did not return a sign-in URL or a connected device")
		}
		select {
		case <-ctx.Done():
			return nil, 0, ctx.Err()
		case <-ticker.C:
		}
	}
}
