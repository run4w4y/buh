package provider

import (
	"context"
	"fmt"
	"net/http"

	"github.com/hashicorp/terraform-plugin-framework/path"
	"github.com/hashicorp/terraform-plugin-framework/resource"
	"github.com/hashicorp/terraform-plugin-framework/resource/schema"
	"github.com/hashicorp/terraform-plugin-framework/resource/schema/planmodifier"
	"github.com/hashicorp/terraform-plugin-framework/resource/schema/stringdefault"
	"github.com/hashicorp/terraform-plugin-framework/resource/schema/stringplanmodifier"
	"github.com/hashicorp/terraform-plugin-framework/types"

	"github.com/run4w4y/buh/terraform-provider-buh/internal/client"
)

var (
	_ resource.Resource                = &RuleBundleResource{}
	_ resource.ResourceWithImportState = &RuleBundleResource{}
)

type RuleBundleResource struct {
	client *client.ClientWithResponses
}

type ruleBundleResourceModel struct {
	Slug        types.String   `tfsdk:"slug"`
	Name        types.String   `tfsdk:"name"`
	Description types.String   `tfsdk:"description"`
	RulesDSL    dslStringValue `tfsdk:"rules_dsl"`
}

func NewRuleBundleResource() resource.Resource {
	return &RuleBundleResource{}
}

func (r *RuleBundleResource) Metadata(_ context.Context, req resource.MetadataRequest, resp *resource.MetadataResponse) {
	resp.TypeName = req.ProviderTypeName + "_rule_bundle"
}

func (r *RuleBundleResource) Schema(_ context.Context, _ resource.SchemaRequest, resp *resource.SchemaResponse) {
	resp.Schema = schema.Schema{
		Description: "Manages a routing rule bundle in buh using canonical `.buh` DSL syntax.",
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
			"rules_dsl": schema.StringAttribute{
				CustomType:  dslStringType{},
				Optional:    true,
				Computed:    true,
				Description: "Routing rules, `use` imports, and `@bundle`/`@rule-set` references in `.buh` DSL syntax.",
				PlanModifiers: []planmodifier.String{
					useStateIfSemanticallyEqualDSL(),
				},
			},
		},
	}
}

func (r *RuleBundleResource) Configure(_ context.Context, req resource.ConfigureRequest, resp *resource.ConfigureResponse) {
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

func (r *RuleBundleResource) Create(ctx context.Context, req resource.CreateRequest, resp *resource.CreateResponse) {
	var plan ruleBundleResourceModel
	resp.Diagnostics.Append(req.Plan.Get(ctx, &plan)...)
	if resp.Diagnostics.HasError() {
		return
	}

	res, err := r.client.UpsertBundleWithResponse(ctx, plan.Slug.ValueString(), bundleInputFromModel(plan))
	if err != nil {
		resp.Diagnostics.AddError("Create rule bundle request failed", err.Error())
		return
	}

	if res.StatusCode() != http.StatusOK || res.JSON200 == nil {
		resp.Diagnostics.AddError("Create rule bundle failed", formatAPIError("upsert bundle", res.StatusCode(), res.JSONDefault, res.Body))
		return
	}

	resp.Diagnostics.Append(resp.State.Set(ctx, bundleModelFromAPI(*res.JSON200, plan.RulesDSL))...)
}

func (r *RuleBundleResource) Read(ctx context.Context, req resource.ReadRequest, resp *resource.ReadResponse) {
	var state ruleBundleResourceModel
	resp.Diagnostics.Append(req.State.Get(ctx, &state)...)
	if resp.Diagnostics.HasError() {
		return
	}

	res, err := r.client.GetBundleWithResponse(ctx, state.Slug.ValueString())
	if err != nil {
		resp.Diagnostics.AddError("Read rule bundle request failed", err.Error())
		return
	}

	if res.StatusCode() == http.StatusNotFound {
		resp.State.RemoveResource(ctx)
		return
	}

	if res.StatusCode() != http.StatusOK || res.JSON200 == nil {
		resp.Diagnostics.AddError("Read rule bundle failed", formatAPIError("read bundle", res.StatusCode(), res.JSONDefault, res.Body))
		return
	}

	resp.Diagnostics.Append(resp.State.Set(ctx, bundleModelFromAPI(*res.JSON200, state.RulesDSL))...)
}

func (r *RuleBundleResource) Update(ctx context.Context, req resource.UpdateRequest, resp *resource.UpdateResponse) {
	var plan ruleBundleResourceModel
	resp.Diagnostics.Append(req.Plan.Get(ctx, &plan)...)
	if resp.Diagnostics.HasError() {
		return
	}

	res, err := r.client.UpsertBundleWithResponse(ctx, plan.Slug.ValueString(), bundleInputFromModel(plan))
	if err != nil {
		resp.Diagnostics.AddError("Update rule bundle request failed", err.Error())
		return
	}

	if res.StatusCode() != http.StatusOK || res.JSON200 == nil {
		resp.Diagnostics.AddError("Update rule bundle failed", formatAPIError("upsert bundle", res.StatusCode(), res.JSONDefault, res.Body))
		return
	}

	resp.Diagnostics.Append(resp.State.Set(ctx, bundleModelFromAPI(*res.JSON200, plan.RulesDSL))...)
}

func (r *RuleBundleResource) Delete(ctx context.Context, req resource.DeleteRequest, resp *resource.DeleteResponse) {
	var state ruleBundleResourceModel
	resp.Diagnostics.Append(req.State.Get(ctx, &state)...)
	if resp.Diagnostics.HasError() {
		return
	}

	res, err := r.client.DeleteBundleWithResponse(ctx, state.Slug.ValueString())
	if err != nil {
		resp.Diagnostics.AddError("Delete rule bundle request failed", err.Error())
		return
	}

	if res.StatusCode() != http.StatusNoContent && res.StatusCode() != http.StatusNotFound {
		resp.Diagnostics.AddError("Delete rule bundle failed", formatAPIError("delete bundle", res.StatusCode(), res.JSONDefault, res.Body))
	}
}

func (r *RuleBundleResource) ImportState(ctx context.Context, req resource.ImportStateRequest, resp *resource.ImportStateResponse) {
	resource.ImportStatePassthroughID(ctx, path.Root("slug"), req, resp)
}

func bundleInputFromModel(m ruleBundleResourceModel) client.RuleBundleInput {
	desc := m.Description.ValueString()
	dsl := ""
	if !m.RulesDSL.IsNull() && !m.RulesDSL.IsUnknown() {
		dsl = m.RulesDSL.ValueString()
	}

	return client.RuleBundleInput{
		Name:        m.Name.ValueString(),
		Description: &desc,
		RulesDsl:    &dsl,
	}
}

func bundleModelFromAPI(dto client.RuleBundleDto, priorDSL dslStringValue) ruleBundleResourceModel {
	return ruleBundleResourceModel{
		Slug:        types.StringValue(dto.Slug),
		Name:        types.StringValue(dto.Name),
		Description: types.StringValue(dto.Description),
		RulesDSL:    preserveSemanticDSL(priorDSL, dto.RulesDsl),
	}
}
