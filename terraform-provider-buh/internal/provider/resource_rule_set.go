package provider

import (
	"context"
	"fmt"
	"net/http"

	"github.com/hashicorp/terraform-plugin-framework/path"
	"github.com/hashicorp/terraform-plugin-framework/resource"
	"github.com/hashicorp/terraform-plugin-framework/resource/schema"
	"github.com/hashicorp/terraform-plugin-framework/resource/schema/int64default"
	"github.com/hashicorp/terraform-plugin-framework/resource/schema/planmodifier"
	"github.com/hashicorp/terraform-plugin-framework/resource/schema/stringdefault"
	"github.com/hashicorp/terraform-plugin-framework/resource/schema/stringplanmodifier"
	"github.com/hashicorp/terraform-plugin-framework/types"

	"github.com/run4w4y/buh/terraform-provider-buh/internal/client"
)

var (
	_ resource.Resource                = &RuleSetResource{}
	_ resource.ResourceWithImportState = &RuleSetResource{}
)

type RuleSetResource struct {
	client *client.ClientWithResponses
}

type ruleSetResourceModel struct {
	Slug                types.String   `tfsdk:"slug"`
	Name                types.String   `tfsdk:"name"`
	Description         types.String   `tfsdk:"description"`
	Kind                types.String   `tfsdk:"kind"`
	RulesDSL            dslStringValue `tfsdk:"rules_dsl"`
	URL                 types.String   `tfsdk:"url"`
	Format              types.String   `tfsdk:"format"`
	RefreshIntervalSecs types.Int64    `tfsdk:"refresh_interval_secs"`
	GeoAliasKind        types.String   `tfsdk:"geo_alias_kind"`
	GeoAliasTag         types.String   `tfsdk:"geo_alias_tag"`
	Synced              types.Bool     `tfsdk:"synced"`
	RawCount            types.Int64    `tfsdk:"raw_count"`
	CompactedCount      types.Int64    `tfsdk:"compacted_count"`
}

func NewRuleSetResource() resource.Resource {
	return &RuleSetResource{}
}

func (r *RuleSetResource) Metadata(_ context.Context, req resource.MetadataRequest, resp *resource.MetadataResponse) {
	resp.TypeName = req.ProviderTypeName + "_rule_set"
}

func (r *RuleSetResource) Schema(_ context.Context, _ resource.SchemaRequest, resp *resource.SchemaResponse) {
	resp.Schema = schema.Schema{
		Description: "Manages a global headless rule set (either authored `.buh` matchers or a synced HTTPS feed).",
		Attributes: map[string]schema.Attribute{
			"slug": schema.StringAttribute{
				Required: true,
				PlanModifiers: []planmodifier.String{
					stringplanmodifier.RequiresReplace(),
				},
			},
			"name": schema.StringAttribute{
				Required: true,
			},
			"description": schema.StringAttribute{
				Optional: true,
				Computed: true,
				Default:  stringdefault.StaticString(""),
			},
			"kind": schema.StringAttribute{
				Required:    true,
				Description: "Rule set origin kind: `authored` or `synced`.",
			},
			"rules_dsl": schema.StringAttribute{
				CustomType:  dslStringType{},
				Optional:    true,
				Computed:    true,
				Description: "Headless `.buh` matchers when `kind = \"authored\"`.",
				PlanModifiers: []planmodifier.String{
					useStateIfSemanticallyEqualDSL(),
				},
			},
			"url": schema.StringAttribute{
				Optional:    true,
				Description: "Upstream HTTPS feed URL when `kind = \"synced\"`.",
			},
			"format": schema.StringAttribute{
				Optional:    true,
				Computed:    true,
				Default:     stringdefault.StaticString("auto"),
				Description: "Feed format hint (`auto`, `mihomo`, `sing-box`, `happ`, `plain-list`) when `kind = \"synced\"`.",
			},
			"refresh_interval_secs": schema.Int64Attribute{
				Optional:    true,
				Computed:    true,
				Default:     int64default.StaticInt64(86400),
				Description: "Background sync interval in seconds when `kind = \"synced\"`.",
			},
			"geo_alias_kind": schema.StringAttribute{
				Optional:    true,
				Description: "Optional geo database namespace (`geosite` or `geoip`) for compact client-native references.",
			},
			"geo_alias_tag": schema.StringAttribute{
				Optional:    true,
				Description: "Optional geo tag paired with `geo_alias_kind` (e.g. `category-ads-all`).",
			},
			"synced": schema.BoolAttribute{
				Computed:    true,
				Description: "Whether the rule set has a compiled/synced snapshot available.",
			},
			"raw_count": schema.Int64Attribute{
				Computed:    true,
				Description: "Number of raw matchers parsed before Stage 1 compaction.",
			},
			"compacted_count": schema.Int64Attribute{
				Computed:    true,
				Description: "Number of canonical matchers after Stage 1 compaction.",
			},
		},
	}
}

func (r *RuleSetResource) Configure(_ context.Context, req resource.ConfigureRequest, resp *resource.ConfigureResponse) {
	if req.ProviderData == nil {
		return
	}

	c, ok := req.ProviderData.(*client.ClientWithResponses)
	if !ok {
		resp.Diagnostics.AddError("Unexpected provider data type", fmt.Sprintf("expected *client.ClientWithResponses, got %T", req.ProviderData))
		return
	}

	r.client = c
}

func (r *RuleSetResource) Create(ctx context.Context, req resource.CreateRequest, resp *resource.CreateResponse) {
	var plan ruleSetResourceModel
	resp.Diagnostics.Append(req.Plan.Get(ctx, &plan)...)
	if resp.Diagnostics.HasError() {
		return
	}

	input, err := ruleSetInputFromModel(plan)
	if err != nil {
		resp.Diagnostics.AddError("Invalid rule set configuration", err.Error())
		return
	}

	res, err := r.client.UpsertRuleSetWithResponse(ctx, plan.Slug.ValueString(), input)
	if err != nil {
		resp.Diagnostics.AddError("Create rule set request failed", err.Error())
		return
	}

	if res.StatusCode() != http.StatusOK || res.JSON200 == nil {
		resp.Diagnostics.AddError("Create rule set failed", formatAPIError("upsert rule set", res.StatusCode(), res.JSONDefault, res.Body))
		return
	}

	resp.Diagnostics.Append(resp.State.Set(ctx, ruleSetModelFromAPI(*res.JSON200, plan))...)
}

func (r *RuleSetResource) Read(ctx context.Context, req resource.ReadRequest, resp *resource.ReadResponse) {
	var state ruleSetResourceModel
	resp.Diagnostics.Append(req.State.Get(ctx, &state)...)
	if resp.Diagnostics.HasError() {
		return
	}

	res, err := r.client.GetRuleSetWithResponse(ctx, state.Slug.ValueString())
	if err != nil {
		resp.Diagnostics.AddError("Read rule set request failed", err.Error())
		return
	}

	if res.StatusCode() == http.StatusNotFound {
		resp.State.RemoveResource(ctx)
		return
	}

	if res.StatusCode() != http.StatusOK || res.JSON200 == nil {
		resp.Diagnostics.AddError("Read rule set failed", formatAPIError("read rule set", res.StatusCode(), res.JSONDefault, res.Body))
		return
	}

	resp.Diagnostics.Append(resp.State.Set(ctx, ruleSetModelFromAPI(*res.JSON200, state))...)
}

func (r *RuleSetResource) Update(ctx context.Context, req resource.UpdateRequest, resp *resource.UpdateResponse) {
	var plan ruleSetResourceModel
	resp.Diagnostics.Append(req.Plan.Get(ctx, &plan)...)
	if resp.Diagnostics.HasError() {
		return
	}

	input, err := ruleSetInputFromModel(plan)
	if err != nil {
		resp.Diagnostics.AddError("Invalid rule set configuration", err.Error())
		return
	}

	res, err := r.client.UpsertRuleSetWithResponse(ctx, plan.Slug.ValueString(), input)
	if err != nil {
		resp.Diagnostics.AddError("Update rule set request failed", err.Error())
		return
	}

	if res.StatusCode() != http.StatusOK || res.JSON200 == nil {
		resp.Diagnostics.AddError("Update rule set failed", formatAPIError("upsert rule set", res.StatusCode(), res.JSONDefault, res.Body))
		return
	}

	resp.Diagnostics.Append(resp.State.Set(ctx, ruleSetModelFromAPI(*res.JSON200, plan))...)
}

func (r *RuleSetResource) Delete(ctx context.Context, req resource.DeleteRequest, resp *resource.DeleteResponse) {
	var state ruleSetResourceModel
	resp.Diagnostics.Append(req.State.Get(ctx, &state)...)
	if resp.Diagnostics.HasError() {
		return
	}

	res, err := r.client.DeleteRuleSetWithResponse(ctx, state.Slug.ValueString())
	if err != nil {
		resp.Diagnostics.AddError("Delete rule set request failed", err.Error())
		return
	}

	if res.StatusCode() != http.StatusNoContent && res.StatusCode() != http.StatusNotFound {
		resp.Diagnostics.AddError("Delete rule set failed", formatAPIError("delete rule set", res.StatusCode(), res.JSONDefault, res.Body))
	}
}

func (r *RuleSetResource) ImportState(ctx context.Context, req resource.ImportStateRequest, resp *resource.ImportStateResponse) {
	resource.ImportStatePassthroughID(ctx, path.Root("slug"), req, resp)
}

func ruleSetInputFromModel(m ruleSetResourceModel) (client.RuleSetInput, error) {
	desc := m.Description.ValueString()
	kind := client.RuleSetSourceKindDto(m.Kind.ValueString())

	source := client.RuleSetSourceDto{
		Kind: kind,
	}

	switch kind {
	case "authored":
		dsl := ""
		if !m.RulesDSL.IsNull() && !m.RulesDSL.IsUnknown() {
			dsl = m.RulesDSL.ValueString()
		}
		source.RulesDsl = &dsl
	case "synced":
		if m.URL.IsNull() || m.URL.ValueString() == "" {
			return client.RuleSetInput{}, fmt.Errorf("`url` is required when `kind = \"synced\"`")
		}
		url := m.URL.ValueString()
		format := client.FeedFormat(m.Format.ValueString())
		interval := uint64(m.RefreshIntervalSecs.ValueInt64())
		source.Url = &url
		source.Format = &format
		source.RefreshIntervalSecs = &interval

		if !m.GeoAliasKind.IsNull() && m.GeoAliasKind.ValueString() != "" && !m.GeoAliasTag.IsNull() && m.GeoAliasTag.ValueString() != "" {
			source.GeoAlias = &client.GeoTag{
				Kind: client.GeoTagKind(m.GeoAliasKind.ValueString()),
				Tag:  m.GeoAliasTag.ValueString(),
			}
		}
	default:
		return client.RuleSetInput{}, fmt.Errorf("unsupported rule set kind %q; expected `authored` or `synced`", kind)
	}

	return client.RuleSetInput{
		Name:        m.Name.ValueString(),
		Description: &desc,
		Source:      source,
	}, nil
}

func ruleSetModelFromAPI(dto client.RuleSetDto, prior ruleSetResourceModel) ruleSetResourceModel {
	out := ruleSetResourceModel{
		Slug:                types.StringValue(dto.Slug),
		Name:                types.StringValue(dto.Name),
		Description:         types.StringValue(dto.Description),
		Kind:                types.StringValue(string(dto.Source.Kind)),
		RulesDSL:            newDSLStringValue(""),
		URL:                 types.StringNull(),
		Format:              prior.Format,
		RefreshIntervalSecs: prior.RefreshIntervalSecs,
		GeoAliasKind:        types.StringNull(),
		GeoAliasTag:         types.StringNull(),
		Synced:              types.BoolValue(dto.Status.Synced),
		RawCount:            types.Int64Value(int64(dto.Status.RawCount)),
		CompactedCount:      types.Int64Value(int64(dto.Status.CompactedCount)),
	}

	if out.Format.IsNull() || out.Format.IsUnknown() {
		out.Format = types.StringValue("auto")
	}
	if out.RefreshIntervalSecs.IsNull() || out.RefreshIntervalSecs.IsUnknown() {
		out.RefreshIntervalSecs = types.Int64Value(86400)
	}

	if dto.Source.RulesDsl != nil {
		out.RulesDSL = preserveSemanticDSL(prior.RulesDSL, *dto.Source.RulesDsl)
	}
	if dto.Source.Url != nil {
		out.URL = types.StringValue(*dto.Source.Url)
	}
	if dto.Source.Format != nil {
		out.Format = types.StringValue(string(*dto.Source.Format))
	}
	if dto.Source.RefreshIntervalSecs != nil {
		out.RefreshIntervalSecs = types.Int64Value(int64(*dto.Source.RefreshIntervalSecs))
	}
	if dto.Source.GeoAlias != nil {
		out.GeoAliasKind = types.StringValue(string(dto.Source.GeoAlias.Kind))
		out.GeoAliasTag = types.StringValue(dto.Source.GeoAlias.Tag)
	}

	return out
}
