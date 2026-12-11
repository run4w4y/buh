package provider

import (
	"context"
	"fmt"
	"net/http"

	"github.com/hashicorp/terraform-plugin-framework/attr"
	"github.com/hashicorp/terraform-plugin-framework/diag"
	"github.com/hashicorp/terraform-plugin-framework/path"
	"github.com/hashicorp/terraform-plugin-framework/resource"
	"github.com/hashicorp/terraform-plugin-framework/resource/schema"
	"github.com/hashicorp/terraform-plugin-framework/resource/schema/booldefault"
	"github.com/hashicorp/terraform-plugin-framework/resource/schema/listdefault"
	"github.com/hashicorp/terraform-plugin-framework/resource/schema/planmodifier"
	"github.com/hashicorp/terraform-plugin-framework/resource/schema/stringdefault"
	"github.com/hashicorp/terraform-plugin-framework/resource/schema/stringplanmodifier"
	"github.com/hashicorp/terraform-plugin-framework/types"

	"github.com/run4w4y/buh/terraform-provider-buh/internal/client"
)

var (
	_ resource.Resource                = &DeviceResource{}
	_ resource.ResourceWithImportState = &DeviceResource{}
	_ resource.ResourceWithModifyPlan  = &DeviceResource{}
)

type DeviceResource struct {
	client *client.ClientWithResponses
}

type deviceResourceModel struct {
	ID              types.String   `tfsdk:"id"`
	Name            types.String   `tfsdk:"name"`
	Enabled         types.Bool     `tfsdk:"enabled"`
	Preset          types.String   `tfsdk:"preset"`
	ClientFormat    types.String   `tfsdk:"client_format"`
	NodeIDs         types.List     `tfsdk:"node_ids"`
	RulesDSL        dslStringValue `tfsdk:"rules_dsl"`
	Note            types.String   `tfsdk:"note"`
	CreatedAt       types.String   `tfsdk:"created_at"`
	UpdatedAt       types.String   `tfsdk:"updated_at"`
	SubscriptionURL types.String   `tfsdk:"subscription_url"`
	InstallURI      types.String   `tfsdk:"install_uri"`
}

func NewDeviceResource() resource.Resource {
	return &DeviceResource{}
}

func (r *DeviceResource) Metadata(_ context.Context, req resource.MetadataRequest, resp *resource.MetadataResponse) {
	resp.TypeName = req.ProviderTypeName + "_device"
}

func (r *DeviceResource) Schema(_ context.Context, _ resource.SchemaRequest, resp *resource.SchemaResponse) {
	emptyStringList, _ := types.ListValue(types.StringType, []attr.Value{})

	resp.Schema = schema.Schema{
		Description: "Manages a VPN client device and its subscription credentials in buh.",
		Attributes: map[string]schema.Attribute{
			"id": schema.StringAttribute{
				Computed: true,
				PlanModifiers: []planmodifier.String{
					stringplanmodifier.UseStateForUnknown(),
				},
			},
			"name": schema.StringAttribute{
				Required: true,
			},
			"enabled": schema.BoolAttribute{
				Optional: true,
				Computed: true,
				Default:  booldefault.StaticBool(true),
			},
			"preset": schema.StringAttribute{
				Optional: true,
				Computed: true,
				Default:  stringdefault.StaticString("desktop"),
			},
			"client_format": schema.StringAttribute{
				Optional: true,
				Computed: true,
				Default:  stringdefault.StaticString("mihomo"),
			},
			"node_ids": schema.ListAttribute{
				ElementType: types.StringType,
				Optional:    true,
				Computed:    true,
				Default:     listdefault.StaticValue(emptyStringList),
			},
			"rules_dsl": schema.StringAttribute{
				CustomType:  dslStringType{},
				Optional:    true,
				Computed:    true,
				Description: "Routing rules, `use` imports, and `@bundle` includes in canonical `.buh` DSL syntax.",
				PlanModifiers: []planmodifier.String{
					useStateIfSemanticallyEqualDSL(),
				},
			},
			"note": schema.StringAttribute{
				Optional: true,
				Computed: true,
				Default:  stringdefault.StaticString(""),
			},
			"created_at": schema.StringAttribute{
				Computed: true,
				PlanModifiers: []planmodifier.String{
					stringplanmodifier.UseStateForUnknown(),
				},
			},
			"updated_at": schema.StringAttribute{
				Computed: true,
			},
			"subscription_url": schema.StringAttribute{
				Computed:  true,
				Sensitive: true,
				PlanModifiers: []planmodifier.String{
					stringplanmodifier.UseStateForUnknown(),
				},
			},
			"install_uri": schema.StringAttribute{
				Computed:  true,
				Sensitive: true,
			},
		},
	}
}

func (r *DeviceResource) Configure(_ context.Context, req resource.ConfigureRequest, resp *resource.ConfigureResponse) {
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

func (r *DeviceResource) Create(ctx context.Context, req resource.CreateRequest, resp *resource.CreateResponse) {
	var plan deviceResourceModel
	resp.Diagnostics.Append(req.Plan.Get(ctx, &plan)...)
	if resp.Diagnostics.HasError() {
		return
	}

	input := deviceInputFromModel(ctx, plan, &resp.Diagnostics)
	if resp.Diagnostics.HasError() {
		return
	}

	res, err := r.client.CreateDeviceWithResponse(ctx, input)
	if err != nil {
		resp.Diagnostics.AddError("Create device request failed", err.Error())
		return
	}

	if res.StatusCode() != http.StatusCreated || res.JSON201 == nil {
		resp.Diagnostics.AddError("Create device failed", formatAPIError("create device", res.StatusCode(), res.JSONDefault, res.Body))
		return
	}

	state := deviceModelFromAPI(ctx, *res.JSON201, plan.RulesDSL, &resp.Diagnostics)
	if resp.Diagnostics.HasError() {
		return
	}

	resp.Diagnostics.Append(resp.State.Set(ctx, state)...)
}

func (r *DeviceResource) Read(ctx context.Context, req resource.ReadRequest, resp *resource.ReadResponse) {
	var state deviceResourceModel
	resp.Diagnostics.Append(req.State.Get(ctx, &state)...)
	if resp.Diagnostics.HasError() {
		return
	}

	res, err := r.client.GetDeviceWithResponse(ctx, state.ID.ValueString())
	if err != nil {
		resp.Diagnostics.AddError("Read device request failed", err.Error())
		return
	}

	if res.StatusCode() == http.StatusNotFound {
		resp.State.RemoveResource(ctx)
		return
	}

	if res.StatusCode() != http.StatusOK || res.JSON200 == nil {
		resp.Diagnostics.AddError("Read device failed", formatAPIError("read device", res.StatusCode(), res.JSONDefault, res.Body))
		return
	}

	next := deviceModelFromAPI(ctx, *res.JSON200, state.RulesDSL, &resp.Diagnostics)
	if resp.Diagnostics.HasError() {
		return
	}

	resp.Diagnostics.Append(resp.State.Set(ctx, next)...)
}

func (r *DeviceResource) Update(ctx context.Context, req resource.UpdateRequest, resp *resource.UpdateResponse) {
	var plan deviceResourceModel
	resp.Diagnostics.Append(req.Plan.Get(ctx, &plan)...)
	if resp.Diagnostics.HasError() {
		return
	}

	input := deviceInputFromModel(ctx, plan, &resp.Diagnostics)
	if resp.Diagnostics.HasError() {
		return
	}

	res, err := r.client.UpdateDeviceWithResponse(ctx, plan.ID.ValueString(), input)
	if err != nil {
		resp.Diagnostics.AddError("Update device request failed", err.Error())
		return
	}

	if res.StatusCode() != http.StatusOK || res.JSON200 == nil {
		resp.Diagnostics.AddError("Update device failed", formatAPIError("update device", res.StatusCode(), res.JSONDefault, res.Body))
		return
	}

	state := deviceModelFromAPI(ctx, *res.JSON200, plan.RulesDSL, &resp.Diagnostics)
	if resp.Diagnostics.HasError() {
		return
	}

	resp.Diagnostics.Append(resp.State.Set(ctx, state)...)
}

func (r *DeviceResource) Delete(ctx context.Context, req resource.DeleteRequest, resp *resource.DeleteResponse) {
	var state deviceResourceModel
	resp.Diagnostics.Append(req.State.Get(ctx, &state)...)
	if resp.Diagnostics.HasError() {
		return
	}

	res, err := r.client.DeleteDeviceWithResponse(ctx, state.ID.ValueString())
	if err != nil {
		resp.Diagnostics.AddError("Delete device request failed", err.Error())
		return
	}

	if res.StatusCode() != http.StatusNoContent && res.StatusCode() != http.StatusNotFound {
		resp.Diagnostics.AddError("Delete device failed", formatAPIError("delete device", res.StatusCode(), res.JSONDefault, res.Body))
	}
}

func (r *DeviceResource) ImportState(ctx context.Context, req resource.ImportStateRequest, resp *resource.ImportStateResponse) {
	resource.ImportStatePassthroughID(ctx, path.Root("id"), req, resp)
}

func (r *DeviceResource) ModifyPlan(ctx context.Context, req resource.ModifyPlanRequest, resp *resource.ModifyPlanResponse) {
	if req.State.Raw.IsNull() || req.Plan.Raw.IsNull() {
		return
	}

	var state, plan deviceResourceModel
	resp.Diagnostics.Append(req.State.Get(ctx, &state)...)
	resp.Diagnostics.Append(req.Plan.Get(ctx, &plan)...)
	if resp.Diagnostics.HasError() {
		return
	}

	if plan.Name.Equal(state.Name) &&
		plan.Enabled.Equal(state.Enabled) &&
		plan.Preset.Equal(state.Preset) &&
		plan.ClientFormat.Equal(state.ClientFormat) &&
		plan.NodeIDs.Equal(state.NodeIDs) &&
		plan.RulesDSL.Equal(state.RulesDSL) &&
		plan.Note.Equal(state.Note) {
		plan.UpdatedAt = state.UpdatedAt
		plan.InstallURI = state.InstallURI
		resp.Diagnostics.Append(resp.Plan.Set(ctx, plan)...)
	}
}

func deviceInputFromModel(ctx context.Context, m deviceResourceModel, diags *diag.Diagnostics) client.DeviceInput {
	enabled := m.Enabled.ValueBool()
	preset := client.DevicePreset(m.Preset.ValueString())
	clientFormat := m.ClientFormat.ValueString()
	nodeIDs := stringSliceFromList(ctx, m.NodeIDs, diags)
	note := m.Note.ValueString()
	dsl := ""
	if !m.RulesDSL.IsNull() && !m.RulesDSL.IsUnknown() {
		dsl = m.RulesDSL.ValueString()
	}

	return client.DeviceInput{
		Name:         m.Name.ValueString(),
		Enabled:      &enabled,
		Preset:       &preset,
		ClientFormat: &clientFormat,
		NodeIds:      &nodeIDs,
		RulesDsl:     &dsl,
		Note:         &note,
	}
}

func deviceModelFromAPI(ctx context.Context, dto client.DeviceDto, priorDSL dslStringValue, diags *diag.Diagnostics) deviceResourceModel {
	return deviceResourceModel{
		ID:              types.StringValue(dto.Id),
		Name:            types.StringValue(dto.Name),
		Enabled:         types.BoolValue(dto.Enabled),
		Preset:          types.StringValue(string(dto.Preset)),
		ClientFormat:    types.StringValue(dto.ClientFormat),
		NodeIDs:         listFromStringSlice(ctx, dto.NodeIds, diags),
		RulesDSL:        preserveSemanticDSL(priorDSL, dto.RulesDsl),
		Note:            types.StringValue(dto.Note),
		CreatedAt:       types.StringValue(dto.CreatedAt),
		UpdatedAt:       types.StringValue(dto.UpdatedAt),
		SubscriptionURL: types.StringValue(dto.SubscriptionUrl),
		InstallURI:      types.StringPointerValue(dto.InstallUri),
	}
}
