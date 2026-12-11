package provider

import (
	"context"
	"testing"

	"github.com/hashicorp/terraform-plugin-framework/types"

	"github.com/run4w4y/buh/terraform-provider-buh/internal/client"
)

func TestDSLStringSemanticEqualsIgnoresFormattingWhitespace(t *testing.T) {
	ctx := context.Background()
	singleLine := newDSLStringValue("(domain-suffix:openai.com || domain:chatgpt.com) && !ip-cidr:::1/128,no-resolve => proxy\n")
	wrapped := newDSLStringValue("(domain-suffix:openai.com || domain:chatgpt.com) && !ip-cidr:::1/128,no-resolve\n  => proxy")

	eq, diags := singleLine.StringSemanticEquals(ctx, wrapped)
	if diags.HasError() {
		t.Fatalf("unexpected diagnostics: %v", diags)
	}
	if !eq {
		t.Fatalf("expected wrapped canonical DSL to semantically equal single-line heredoc")
	}

	quotedA := newDSLStringValue(`process-name:"Google Chrome" => direct`)
	quotedB := newDSLStringValue(`process-name:"Google  Chrome" => direct`)
	eq, diags = quotedA.StringSemanticEquals(ctx, quotedB)
	if diags.HasError() {
		t.Fatalf("unexpected diagnostics: %v", diags)
	}
	if eq {
		t.Fatalf("expected whitespace inside quotes to remain significant")
	}

	commented := newDSLStringValue("# Header comment\ndomain-suffix:openai.com => proxy # trailing note\nprocess-name:\"App #1\" => direct\n")
	stripped := newDSLStringValue("domain-suffix:openai.com => proxy\nprocess-name:\"App #1\" => direct")
	eq, diags = commented.StringSemanticEquals(ctx, stripped)
	if diags.HasError() {
		t.Fatalf("unexpected diagnostics: %v", diags)
	}
	if !eq {
		t.Fatalf("expected unquoted comments to be ignored while preserving '#' inside quotes")
	}
}

func TestRuleSetModelMappingAuthoredAndSynced(t *testing.T) {
	authoredPlan := ruleSetResourceModel{
		Slug:        types.StringValue("custom-ads"),
		Name:        types.StringValue("Custom Ads"),
		Description: types.StringValue("Hand-authored ad domains"),
		Kind:        types.StringValue("authored"),
		RulesDSL:    newDSLStringValue("domain-suffix:doubleclick.net\n"),
	}

	input, err := ruleSetInputFromModel(authoredPlan)
	if err != nil {
		t.Fatalf("unexpected error for authored rule set: %v", err)
	}
	if input.Source.Kind != "authored" || input.Source.RulesDsl == nil || *input.Source.RulesDsl != "domain-suffix:doubleclick.net\n" {
		t.Fatalf("unexpected authored source payload: %+v", input.Source)
	}

	syncedPlan := ruleSetResourceModel{
		Slug:                types.StringValue("geosite-ads"),
		Name:                types.StringValue("GeoSite Ads"),
		Description:         types.StringValue("Synced ads list"),
		Kind:                types.StringValue("synced"),
		URL:                 types.StringValue("https://example.com/ads.yaml"),
		Format:              types.StringValue("mihomo"),
		RefreshIntervalSecs: types.Int64Value(43200),
		GeoAliasKind:        types.StringValue("geosite"),
		GeoAliasTag:         types.StringValue("category-ads-all"),
	}

	syncedInput, err := ruleSetInputFromModel(syncedPlan)
	if err != nil {
		t.Fatalf("unexpected error for synced rule set: %v", err)
	}
	if syncedInput.Source.Kind != "synced" || syncedInput.Source.Url == nil || *syncedInput.Source.Url != "https://example.com/ads.yaml" {
		t.Fatalf("unexpected synced source payload: %+v", syncedInput.Source)
	}
	if syncedInput.Source.GeoAlias == nil || syncedInput.Source.GeoAlias.Kind != "geosite" || syncedInput.Source.GeoAlias.Tag != "category-ads-all" {
		t.Fatalf("expected geo_alias to round-trip, got %+v", syncedInput.Source.GeoAlias)
	}

	roundTripped := ruleSetModelFromAPI(client.RuleSetDto{
		Slug:        "geosite-ads",
		Name:        "GeoSite Ads",
		Description: "Synced ads list",
		Source:      syncedInput.Source,
		Status: client.RuleSetStatus{
			Synced:         true,
			RawCount:       120,
			CompactedCount: 95,
		},
	}, syncedPlan)

	if !roundTripped.Synced.ValueBool() || roundTripped.CompactedCount.ValueInt64() != 95 {
		t.Fatalf("unexpected telemetry mapping: synced=%v compacted=%v", roundTripped.Synced, roundTripped.CompactedCount)
	}
	if roundTripped.GeoAliasTag.ValueString() != "category-ads-all" {
		t.Fatalf("unexpected geo alias tag: %v", roundTripped.GeoAliasTag)
	}
}
