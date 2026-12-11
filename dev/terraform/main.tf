terraform {
  required_providers {
    buh = {
      source = "registry.terraform.io/run4w4y/buh"
    }
  }
}

provider "buh" {}

# ---------------------------------------------------------------------------
# Edge VPN nodes (API-managed)
# ---------------------------------------------------------------------------

resource "buh_node" "eu_fra_1" {
  id      = "eu-fra-1"
  code    = "de"
  label   = "Frankfurt"
  address = "198.51.100.10"
  enabled = true

  xray = {
    port        = 443
    sni         = "www.example.com"
    fingerprint = "chrome"
  }

  hysteria = {
    port = 443
    sni  = "hy2-de.example.com"
  }
}

resource "buh_node" "eu_ams_1" {
  id      = "eu-ams-1"
  code    = "nl"
  label   = "Amsterdam"
  address = "198.51.100.20"
  enabled = true

  xray = {
    port        = 443
    sni         = "www.example.com"
    fingerprint = "firefox"
  }

  hysteria = {
    port = 8443
    sni  = "hy2-nl.example.com"
  }
}

resource "buh_node" "us_nyc_1" {
  id      = "us-nyc-1"
  code    = "us"
  label   = "New York"
  address = "198.51.100.30"
  enabled = true

  xray = {
    port        = 443
    sni         = "www.example.com"
    fingerprint = "chrome"
  }
}

resource "buh_node" "jp_tok_1" {
  id      = "jp-tok-1"
  code    = "jp"
  label   = "Tokyo (standby)"
  address = "198.51.100.40"
  enabled = false

  xray = {
    port        = 443
    sni         = "www.example.com"
    fingerprint = "safari"
  }

  hysteria = {
    port = 443
    sni  = "hy2-jp.example.com"
  }
}

# ---------------------------------------------------------------------------
# Global headless rule sets
# ---------------------------------------------------------------------------

resource "buh_rule_set" "geosite_ads" {
  slug                  = "geosite-ads"
  name                  = "GeoSite Ads"
  description           = "Community ad & tracker domains synced from MetaCubeX"
  kind                  = "synced"
  url                   = "https://raw.githubusercontent.com/MetaCubeX/meta-rules-dat/meta/geo/geosite/category-ads-all.yaml"
  format                = "mihomo"
  refresh_interval_secs = 86400
  geo_alias_kind        = "geosite"
  geo_alias_tag         = "category-ads-all"
}

# ---------------------------------------------------------------------------
# Routing rule bundles (using canonical buh DSL)
# ---------------------------------------------------------------------------

resource "buh_rule_bundle" "block_ads" {
  slug        = "block-ads"
  name        = "Ad & Tracker Block"
  description = "Reject common ad networks and telemetry endpoints"

  rules_dsl = file("${path.module}/rules/block-ads.buh")

  depends_on = [buh_rule_set.geosite_ads]
}

resource "buh_rule_bundle" "ai_dev" {
  slug        = "ai-dev"
  name        = "AI & Dev Tools"
  description = "Route LLM, code hosting, and cloud developer tools through VPN"

  rules_dsl = file("${path.module}/rules/ai-dev.buh")
}

resource "buh_rule_bundle" "streaming" {
  slug        = "streaming"
  name        = "Streaming & Media"
  description = "Video and music streaming platforms"

  rules_dsl = file("${path.module}/rules/streaming.buh")
}

resource "buh_rule_bundle" "direct_lan" {
  slug        = "direct-lan"
  name        = "Direct LAN & Local"
  description = "Keep private networks and local services off the tunnel"

  rules_dsl = file("${path.module}/rules/direct-lan.buh")
}

# ---------------------------------------------------------------------------
# Client devices
# ---------------------------------------------------------------------------

resource "buh_device" "macbook_pro" {
  name          = "macbook-pro"
  enabled       = true
  preset        = "desktop"
  client_format = "mihomo"
  note          = "Primary workstation (macOS)"

  rules_dsl = file("${path.module}/rules/macbook-pro.buh")

  depends_on = [
    buh_rule_bundle.block_ads,
    buh_rule_bundle.ai_dev,
    buh_rule_bundle.streaming,
    buh_node.eu_fra_1,
    buh_node.eu_ams_1,
    buh_node.us_nyc_1,
  ]
}

resource "buh_device" "gaming_pc" {
  name          = "gaming-pc"
  enabled       = true
  preset        = "desktop"
  client_format = "sing-box"
  note          = "Low-latency EU nodes only (sing-box)"

  rules_dsl = file("${path.module}/rules/gaming-pc.buh")

  node_ids = [
    buh_node.eu_fra_1.id,
    buh_node.eu_ams_1.id,
  ]

  depends_on = [
    buh_rule_bundle.block_ads,
    buh_rule_bundle.direct_lan,
  ]
}

resource "buh_device" "pixel_9" {
  name          = "pixel-9"
  enabled       = true
  preset        = "mobile"
  client_format = "happ"
  note          = "Android phone (Happ)"

  rules_dsl = <<-EOT
    @${buh_rule_bundle.block_ads.slug}
    @${buh_rule_bundle.ai_dev.slug}
  EOT
}

resource "buh_device" "work_laptop" {
  name          = "work-laptop"
  enabled       = false
  preset        = "desktop"
  client_format = "mihomo"
  note          = "Temporarily disabled"

  rules_dsl = "@${buh_rule_bundle.ai_dev.slug}"
}
