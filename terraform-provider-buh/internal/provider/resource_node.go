package provider

import (
	"context"
	"fmt"
	"net/http"

	"github.com/hashicorp/terraform-plugin-framework/path"
	"github.com/hashicorp/terraform-plugin-framework/resource"
	"github.com/hashicorp/terraform-plugin-framework/resource/schema"
	"github.com/hashicorp/terraform-plugin-framework/resource/schema/booldefault"
	"github.com/hashicorp/terraform-plugin-framework/resource/schema/int64default"
	"github.com/hashicorp/terraform-plugin-framework/resource/schema/planmodifier"
	"github.com/hashicorp/terraform-plugin-framework/resource/schema/stringdefault"
	"github.com/hashicorp/terraform-plugin-framework/resource/schema/stringplanmodifier"
	"github.com/hashicorp/terraform-plugin-framework/types"

	"github.com/run4w4y/buh/terraform-provider-buh/internal/client"
)

var (
	_ resource.Resource                = &NodeResource{}
	_ resource.ResourceWithImportState = &NodeResource{}
)

type NodeResource struct {
	client *client.ClientWithResponses
}

type xrayEndpointModel struct {
	Port        types.Int64  `tfsdk:"port"`
	Sni         types.String `tfsdk:"sni"`
	Fingerprint types.String `tfsdk:"fingerprint"`
	ApiAddr     types.String `tfsdk:"api_addr"`
	InboundTag  types.String `tfsdk:"inbound_tag"`
}

type hysteriaEndpointModel struct {
	Port    types.Int64  `tfsdk:"port"`
	Sni     types.String `tfsdk:"sni"`
	ApiAddr types.String `tfsdk:"api_addr"`
}

type nodeResourceModel struct {
	ID       types.String           `tfsdk:"id"`
	Code     types.String           `tfsdk:"code"`
	Label    types.String           `tfsdk:"label"`
	Address  types.String           `tfsdk:"address"`
	Enabled  types.Bool             `tfsdk:"enabled"`
	Xray     *xrayEndpointModel     `tfsdk:"xray"`
	Hysteria *hysteriaEndpointModel `tfsdk:"hysteria"`
}

func NewNodeResource() resource.Resource {
	return &NodeResource{}
}

func (r *NodeResource) Metadata(_ context.Context, req resource.MetadataRequest, resp *resource.MetadataResponse) {
	resp.TypeName = req.ProviderTypeName + "_node"
}

func (r *NodeResource) Schema(_ context.Context, _ resource.SchemaRequest, resp *resource.SchemaResponse) {
	resp.Schema = schema.Schema{
		Description: "Manages an API-sourced edge VPN node in buh (requires `BUH_NODES__API_ENABLED=true`).",
		Attributes: map[string]schema.Attribute{
			"id": schema.StringAttribute{
				Required: true,
				PlanModifiers: []planmodifier.String{
					stringplanmodifier.RequiresReplace(),
				},
			},
			"code": schema.StringAttribute{
				Required: true,
			},
			"label": schema.StringAttribute{
				Required: true,
			},
			"address": schema.StringAttribute{
				Required: true,
			},
			"enabled": schema.BoolAttribute{
				Optional: true,
				Computed: true,
				Default:  booldefault.StaticBool(true),
			},
			"xray": schema.SingleNestedAttribute{
				Optional: true,
				Attributes: map[string]schema.Attribute{
					"port": schema.Int64Attribute{
						Optional: true,
						Computed: true,
						Default:  int64default.StaticInt64(443),
					},
					"sni": schema.StringAttribute{
						Required: true,
					},
					"fingerprint": schema.StringAttribute{
						Optional: true,
						Computed: true,
						Default:  stringdefault.StaticString("chrome"),
					},
					"api_addr": schema.StringAttribute{
						Optional: true,
					},
					"inbound_tag": schema.StringAttribute{
						Optional: true,
					},
				},
			},
			"hysteria": schema.SingleNestedAttribute{
				Optional: true,
				Attributes: map[string]schema.Attribute{
					"port": schema.Int64Attribute{
						Optional: true,
						Computed: true,
						Default:  int64default.StaticInt64(443),
					},
					"sni": schema.StringAttribute{
						Required: true,
					},
					"api_addr": schema.StringAttribute{
						Optional: true,
					},
				},
			},
		},
	}
}

func (r *NodeResource) Configure(_ context.Context, req resource.ConfigureRequest, resp *resource.ConfigureResponse) {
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

func (r *NodeResource) Create(ctx context.Context, req resource.CreateRequest, resp *resource.CreateResponse) {
	var plan nodeResourceModel
	resp.Diagnostics.Append(req.Plan.Get(ctx, &plan)...)
	if resp.Diagnostics.HasError() {
		return
	}

	res, err := r.client.CreateNodeWithResponse(ctx, nodeConfigFromModel(plan))
	if err != nil {
		resp.Diagnostics.AddError("Create node request failed", err.Error())
		return
	}

	if res.StatusCode() != http.StatusCreated || res.JSON201 == nil {
		resp.Diagnostics.AddError("Create node failed", formatAPIError("create node", res.StatusCode(), res.JSONDefault, res.Body))
		return
	}

	resp.Diagnostics.Append(resp.State.Set(ctx, nodeModelFromConfig(res.JSON201.Config))...)
}

func (r *NodeResource) Read(ctx context.Context, req resource.ReadRequest, resp *resource.ReadResponse) {
	var state nodeResourceModel
	resp.Diagnostics.Append(req.State.Get(ctx, &state)...)
	if resp.Diagnostics.HasError() {
		return
	}

	res, err := r.client.GetNodeWithResponse(ctx, state.ID.ValueString())
	if err != nil {
		resp.Diagnostics.AddError("Read node request failed", err.Error())
		return
	}

	if res.StatusCode() == http.StatusNotFound {
		resp.State.RemoveResource(ctx)
		return
	}

	if res.StatusCode() != http.StatusOK || res.JSON200 == nil {
		resp.Diagnostics.AddError("Read node failed", formatAPIError("read node", res.StatusCode(), res.JSONDefault, res.Body))
		return
	}

	resp.Diagnostics.Append(resp.State.Set(ctx, nodeModelFromConfig(res.JSON200.Config))...)
}

func (r *NodeResource) Update(ctx context.Context, req resource.UpdateRequest, resp *resource.UpdateResponse) {
	var plan nodeResourceModel
	resp.Diagnostics.Append(req.Plan.Get(ctx, &plan)...)
	if resp.Diagnostics.HasError() {
		return
	}

	res, err := r.client.UpdateNodeWithResponse(ctx, plan.ID.ValueString(), nodeConfigFromModel(plan))
	if err != nil {
		resp.Diagnostics.AddError("Update node request failed", err.Error())
		return
	}

	if res.StatusCode() != http.StatusOK || res.JSON200 == nil {
		resp.Diagnostics.AddError("Update node failed", formatAPIError("update node", res.StatusCode(), res.JSONDefault, res.Body))
		return
	}

	resp.Diagnostics.Append(resp.State.Set(ctx, nodeModelFromConfig(res.JSON200.Config))...)
}

func (r *NodeResource) Delete(ctx context.Context, req resource.DeleteRequest, resp *resource.DeleteResponse) {
	var state nodeResourceModel
	resp.Diagnostics.Append(req.State.Get(ctx, &state)...)
	if resp.Diagnostics.HasError() {
		return
	}

	res, err := r.client.DeleteNodeWithResponse(ctx, state.ID.ValueString())
	if err != nil {
		resp.Diagnostics.AddError("Delete node request failed", err.Error())
		return
	}

	if res.StatusCode() != http.StatusNoContent && res.StatusCode() != http.StatusNotFound {
		resp.Diagnostics.AddError("Delete node failed", formatAPIError("delete node", res.StatusCode(), res.JSONDefault, res.Body))
	}
}

func (r *NodeResource) ImportState(ctx context.Context, req resource.ImportStateRequest, resp *resource.ImportStateResponse) {
	resource.ImportStatePassthroughID(ctx, path.Root("id"), req, resp)
}

func nodeConfigFromModel(m nodeResourceModel) client.NodeConfig {
	cfg := client.NodeConfig{
		Id:      m.ID.ValueString(),
		Code:    m.Code.ValueString(),
		Label:   m.Label.ValueString(),
		Address: m.Address.ValueString(),
		Enabled: m.Enabled.ValueBool(),
	}

	if m.Xray != nil {
		cfg.Xray = &client.XrayEndpoint{
			Port:        uint16(m.Xray.Port.ValueInt64()),
			Sni:         m.Xray.Sni.ValueString(),
			Fingerprint: m.Xray.Fingerprint.ValueString(),
			ApiAddr:     stringPtrOrNil(m.Xray.ApiAddr),
			InboundTag:  stringPtrOrNil(m.Xray.InboundTag),
		}
	}

	if m.Hysteria != nil {
		cfg.Hysteria = &client.HysteriaEndpoint{
			Port:    uint16(m.Hysteria.Port.ValueInt64()),
			Sni:     m.Hysteria.Sni.ValueString(),
			ApiAddr: stringPtrOrNil(m.Hysteria.ApiAddr),
		}
	}

	return cfg
}

func nodeModelFromConfig(cfg client.NodeConfig) nodeResourceModel {
	m := nodeResourceModel{
		ID:      types.StringValue(cfg.Id),
		Code:    types.StringValue(cfg.Code),
		Label:   types.StringValue(cfg.Label),
		Address: types.StringValue(cfg.Address),
		Enabled: types.BoolValue(cfg.Enabled),
	}

	if cfg.Xray != nil {
		m.Xray = &xrayEndpointModel{
			Port:        types.Int64Value(int64(cfg.Xray.Port)),
			Sni:         types.StringValue(cfg.Xray.Sni),
			Fingerprint: types.StringValue(cfg.Xray.Fingerprint),
			ApiAddr:     stringValueOrNull(cfg.Xray.ApiAddr),
			InboundTag:  stringValueOrNull(cfg.Xray.InboundTag),
		}
	}

	if cfg.Hysteria != nil {
		m.Hysteria = &hysteriaEndpointModel{
			Port:    types.Int64Value(int64(cfg.Hysteria.Port)),
			Sni:     types.StringValue(cfg.Hysteria.Sni),
			ApiAddr: stringValueOrNull(cfg.Hysteria.ApiAddr),
		}
	}

	return m
}
