package provider

import (
	"context"
	"fmt"
	"net/http"

	"github.com/hashicorp/terraform-plugin-framework/path"
	"github.com/hashicorp/terraform-plugin-framework/resource"
	"github.com/hashicorp/terraform-plugin-framework/resource/schema"
	"github.com/hashicorp/terraform-plugin-framework/resource/schema/planmodifier"
	"github.com/hashicorp/terraform-plugin-framework/resource/schema/stringplanmodifier"
	"github.com/hashicorp/terraform-plugin-framework/types"

	"github.com/run4w4y/buh/terraform-provider-buh/internal/client"
)

var (
	_ resource.Resource                = &NodeOverrideResource{}
	_ resource.ResourceWithImportState = &NodeOverrideResource{}
)

type NodeOverrideResource struct {
	client *client.ClientWithResponses
}

type xrayOverrideModel struct {
	Enabled     types.Bool   `tfsdk:"enabled"`
	Port        types.Int64  `tfsdk:"port"`
	Sni         types.String `tfsdk:"sni"`
	Fingerprint types.String `tfsdk:"fingerprint"`
	ApiAddr     types.String `tfsdk:"api_addr"`
	InboundTag  types.String `tfsdk:"inbound_tag"`
}

type hysteriaOverrideModel struct {
	Enabled types.Bool   `tfsdk:"enabled"`
	Port    types.Int64  `tfsdk:"port"`
	Sni     types.String `tfsdk:"sni"`
	ApiAddr types.String `tfsdk:"api_addr"`
}

type nodeOverrideResourceModel struct {
	NodeID   types.String           `tfsdk:"node_id"`
	Enabled  types.Bool             `tfsdk:"enabled"`
	Code     types.String           `tfsdk:"code"`
	Label    types.String           `tfsdk:"label"`
	Address  types.String           `tfsdk:"address"`
	Xray     *xrayOverrideModel     `tfsdk:"xray"`
	Hysteria *hysteriaOverrideModel `tfsdk:"hysteria"`
}

func NewNodeOverrideResource() resource.Resource {
	return &NodeOverrideResource{}
}

func (r *NodeOverrideResource) Metadata(_ context.Context, req resource.MetadataRequest, resp *resource.MetadataResponse) {
	resp.TypeName = req.ProviderTypeName + "_node_override"
}

func (r *NodeOverrideResource) Schema(_ context.Context, _ resource.SchemaRequest, resp *resource.SchemaResponse) {
	resp.Schema = schema.Schema{
		Description: "Manages operator overrides applied on top of a discovered edge node.",
		Attributes: map[string]schema.Attribute{
			"node_id": schema.StringAttribute{
				Required: true,
				PlanModifiers: []planmodifier.String{
					stringplanmodifier.RequiresReplace(),
				},
			},
			"enabled": schema.BoolAttribute{Optional: true},
			"code":    schema.StringAttribute{Optional: true},
			"label":   schema.StringAttribute{Optional: true},
			"address": schema.StringAttribute{Optional: true},
			"xray": schema.SingleNestedAttribute{
				Optional: true,
				Attributes: map[string]schema.Attribute{
					"enabled":     schema.BoolAttribute{Optional: true},
					"port":        schema.Int64Attribute{Optional: true},
					"sni":         schema.StringAttribute{Optional: true},
					"fingerprint": schema.StringAttribute{Optional: true},
					"api_addr":    schema.StringAttribute{Optional: true},
					"inbound_tag": schema.StringAttribute{Optional: true},
				},
			},
			"hysteria": schema.SingleNestedAttribute{
				Optional: true,
				Attributes: map[string]schema.Attribute{
					"enabled":  schema.BoolAttribute{Optional: true},
					"port":     schema.Int64Attribute{Optional: true},
					"sni":      schema.StringAttribute{Optional: true},
					"api_addr": schema.StringAttribute{Optional: true},
				},
			},
		},
	}
}

func (r *NodeOverrideResource) Configure(_ context.Context, req resource.ConfigureRequest, resp *resource.ConfigureResponse) {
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

func (r *NodeOverrideResource) Create(ctx context.Context, req resource.CreateRequest, resp *resource.CreateResponse) {
	var plan nodeOverrideResourceModel
	resp.Diagnostics.Append(req.Plan.Get(ctx, &plan)...)
	if resp.Diagnostics.HasError() {
		return
	}

	res, err := r.client.UpsertNodeOverrideWithResponse(ctx, plan.NodeID.ValueString(), nodeOverrideInputFromModel(plan))
	if err != nil {
		resp.Diagnostics.AddError("Upsert node override request failed", err.Error())
		return
	}

	if res.StatusCode() != http.StatusOK || res.JSON200 == nil {
		resp.Diagnostics.AddError("Upsert node override failed", formatAPIError("upsert node override", res.StatusCode(), res.JSONDefault, res.Body))
		return
	}

	if res.JSON200.Overrides != nil {
		resp.Diagnostics.Append(resp.State.Set(ctx, nodeOverrideModelFromAPI(*res.JSON200.Overrides))...)
	} else {
		resp.Diagnostics.Append(resp.State.Set(ctx, plan)...)
	}
}

func (r *NodeOverrideResource) Read(ctx context.Context, req resource.ReadRequest, resp *resource.ReadResponse) {
	var state nodeOverrideResourceModel
	resp.Diagnostics.Append(req.State.Get(ctx, &state)...)
	if resp.Diagnostics.HasError() {
		return
	}

	res, err := r.client.GetNodeOverrideWithResponse(ctx, state.NodeID.ValueString())
	if err != nil {
		resp.Diagnostics.AddError("Read node override request failed", err.Error())
		return
	}

	if res.StatusCode() == http.StatusNotFound {
		resp.State.RemoveResource(ctx)
		return
	}

	if res.StatusCode() != http.StatusOK || res.JSON200 == nil {
		resp.Diagnostics.AddError("Read node override failed", formatAPIError("read node override", res.StatusCode(), res.JSONDefault, res.Body))
		return
	}

	resp.Diagnostics.Append(resp.State.Set(ctx, nodeOverrideModelFromAPI(*res.JSON200))...)
}

func (r *NodeOverrideResource) Update(ctx context.Context, req resource.UpdateRequest, resp *resource.UpdateResponse) {
	var plan nodeOverrideResourceModel
	resp.Diagnostics.Append(req.Plan.Get(ctx, &plan)...)
	if resp.Diagnostics.HasError() {
		return
	}

	res, err := r.client.UpsertNodeOverrideWithResponse(ctx, plan.NodeID.ValueString(), nodeOverrideInputFromModel(plan))
	if err != nil {
		resp.Diagnostics.AddError("Update node override request failed", err.Error())
		return
	}

	if res.StatusCode() != http.StatusOK || res.JSON200 == nil {
		resp.Diagnostics.AddError("Update node override failed", formatAPIError("update node override", res.StatusCode(), res.JSONDefault, res.Body))
		return
	}

	if res.JSON200.Overrides != nil {
		resp.Diagnostics.Append(resp.State.Set(ctx, nodeOverrideModelFromAPI(*res.JSON200.Overrides))...)
	} else {
		resp.Diagnostics.Append(resp.State.Set(ctx, plan)...)
	}
}

func (r *NodeOverrideResource) Delete(ctx context.Context, req resource.DeleteRequest, resp *resource.DeleteResponse) {
	var state nodeOverrideResourceModel
	resp.Diagnostics.Append(req.State.Get(ctx, &state)...)
	if resp.Diagnostics.HasError() {
		return
	}

	res, err := r.client.DeleteNodeOverrideWithResponse(ctx, state.NodeID.ValueString())
	if err != nil {
		resp.Diagnostics.AddError("Delete node override request failed", err.Error())
		return
	}

	if res.StatusCode() != http.StatusNoContent && res.StatusCode() != http.StatusNotFound {
		resp.Diagnostics.AddError("Delete node override failed", formatAPIError("delete node override", res.StatusCode(), res.JSONDefault, res.Body))
	}
}

func (r *NodeOverrideResource) ImportState(ctx context.Context, req resource.ImportStateRequest, resp *resource.ImportStateResponse) {
	resource.ImportStatePassthroughID(ctx, path.Root("node_id"), req, resp)
}

func nodeOverrideInputFromModel(m nodeOverrideResourceModel) client.NodeOverrideInput {
	input := client.NodeOverrideInput{
		Enabled: boolPtrOrNil(m.Enabled),
		Code:    stringPtrOrNil(m.Code),
		Label:   stringPtrOrNil(m.Label),
		Address: stringPtrOrNil(m.Address),
	}

	if m.Xray != nil {
		input.Xray = &client.XrayOverride{
			Enabled:     boolPtrOrNil(m.Xray.Enabled),
			Port:        uint16PtrOrNil(m.Xray.Port),
			Sni:         stringPtrOrNil(m.Xray.Sni),
			Fingerprint: stringPtrOrNil(m.Xray.Fingerprint),
			ApiAddr:     stringPtrOrNil(m.Xray.ApiAddr),
			InboundTag:  stringPtrOrNil(m.Xray.InboundTag),
		}
	}

	if m.Hysteria != nil {
		input.Hysteria = &client.HysteriaOverride{
			Enabled: boolPtrOrNil(m.Hysteria.Enabled),
			Port:    uint16PtrOrNil(m.Hysteria.Port),
			Sni:     stringPtrOrNil(m.Hysteria.Sni),
			ApiAddr: stringPtrOrNil(m.Hysteria.ApiAddr),
		}
	}

	return input
}

func nodeOverrideModelFromAPI(ov client.NodeOverride) nodeOverrideResourceModel {
	m := nodeOverrideResourceModel{
		NodeID:  types.StringValue(ov.NodeId),
		Enabled: boolValueOrNull(ov.Enabled),
		Code:    stringValueOrNull(ov.Code),
		Label:   stringValueOrNull(ov.Label),
		Address: stringValueOrNull(ov.Address),
	}

	if ov.Xray != nil {
		m.Xray = &xrayOverrideModel{
			Enabled:     boolValueOrNull(ov.Xray.Enabled),
			Port:        int64ValueOrNullUint16(ov.Xray.Port),
			Sni:         stringValueOrNull(ov.Xray.Sni),
			Fingerprint: stringValueOrNull(ov.Xray.Fingerprint),
			ApiAddr:     stringValueOrNull(ov.Xray.ApiAddr),
			InboundTag:  stringValueOrNull(ov.Xray.InboundTag),
		}
	}

	if ov.Hysteria != nil {
		m.Hysteria = &hysteriaOverrideModel{
			Enabled: boolValueOrNull(ov.Hysteria.Enabled),
			Port:    int64ValueOrNullUint16(ov.Hysteria.Port),
			Sni:     stringValueOrNull(ov.Hysteria.Sni),
			ApiAddr: stringValueOrNull(ov.Hysteria.ApiAddr),
		}
	}

	return m
}
