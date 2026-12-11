package provider

import (
	"context"
	"fmt"
	"net/http"

	"github.com/hashicorp/terraform-plugin-framework/datasource"
	"github.com/hashicorp/terraform-plugin-framework/datasource/schema"
	"github.com/hashicorp/terraform-plugin-framework/types"

	"github.com/run4w4y/buh/terraform-provider-buh/internal/client"
)

var _ datasource.DataSource = &NodesDataSource{}

type NodesDataSource struct {
	client *client.ClientWithResponses
}

type nodeSummaryModel struct {
	ID         types.String `tfsdk:"id"`
	Code       types.String `tfsdk:"code"`
	Label      types.String `tfsdk:"label"`
	Address    types.String `tfsdk:"address"`
	Enabled    types.Bool   `tfsdk:"enabled"`
	Health     types.String `tfsdk:"health"`
	Customized types.Bool   `tfsdk:"customized"`
}

type nodesDataSourceModel struct {
	CanManageNodes types.Bool         `tfsdk:"can_manage_nodes"`
	Nodes          []nodeSummaryModel `tfsdk:"nodes"`
}

func NewNodesDataSource() datasource.DataSource {
	return &NodesDataSource{}
}

func (d *NodesDataSource) Metadata(_ context.Context, req datasource.MetadataRequest, resp *datasource.MetadataResponse) {
	resp.TypeName = req.ProviderTypeName + "_nodes"
}

func (d *NodesDataSource) Schema(_ context.Context, _ datasource.SchemaRequest, resp *datasource.SchemaResponse) {
	resp.Schema = schema.Schema{
		Description: "Reads the resolved edge VPN nodes currently known to buh.",
		Attributes: map[string]schema.Attribute{
			"can_manage_nodes": schema.BoolAttribute{Computed: true},
			"nodes": schema.ListNestedAttribute{
				Computed: true,
				NestedObject: schema.NestedAttributeObject{
					Attributes: map[string]schema.Attribute{
						"id":         schema.StringAttribute{Computed: true},
						"code":       schema.StringAttribute{Computed: true},
						"label":      schema.StringAttribute{Computed: true},
						"address":    schema.StringAttribute{Computed: true},
						"enabled":    schema.BoolAttribute{Computed: true},
						"health":     schema.StringAttribute{Computed: true},
						"customized": schema.BoolAttribute{Computed: true},
					},
				},
			},
		},
	}
}

func (d *NodesDataSource) Configure(_ context.Context, req datasource.ConfigureRequest, resp *datasource.ConfigureResponse) {
	if req.ProviderData == nil {
		return
	}

	c, ok := req.ProviderData.(*client.ClientWithResponses)
	if !ok {
		resp.Diagnostics.AddError("Unexpected provider data type", fmt.Sprintf("expected *client.ClientWithResponses, got %T", req.ProviderData))
		return
	}

	d.client = c
}

func (d *NodesDataSource) Read(ctx context.Context, _ datasource.ReadRequest, resp *datasource.ReadResponse) {
	res, err := d.client.GetNodesOverviewWithResponse(ctx)
	if err != nil {
		resp.Diagnostics.AddError("Read nodes overview request failed", err.Error())
		return
	}

	if res.StatusCode() != http.StatusOK || res.JSON200 == nil {
		resp.Diagnostics.AddError("Read nodes overview failed", formatAPIError("read nodes overview", res.StatusCode(), res.JSONDefault, res.Body))
		return
	}

	nodes := make([]nodeSummaryModel, 0, len(res.JSON200.Nodes))
	for _, n := range res.JSON200.Nodes {
		nodes = append(nodes, nodeSummaryModel{
			ID:         types.StringValue(n.Config.Id),
			Code:       types.StringValue(n.Config.Code),
			Label:      types.StringValue(n.Config.Label),
			Address:    types.StringValue(n.Config.Address),
			Enabled:    types.BoolValue(n.Config.Enabled),
			Health:     types.StringValue(string(n.Health)),
			Customized: types.BoolValue(n.Customized),
		})
	}

	state := nodesDataSourceModel{
		CanManageNodes: types.BoolValue(res.JSON200.CanManageNodes),
		Nodes:          nodes,
	}

	resp.Diagnostics.Append(resp.State.Set(ctx, state)...)
}
