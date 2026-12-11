package provider

import (
	"context"
	"fmt"
	"net/http"
	"os"
	"strings"

	"github.com/hashicorp/terraform-plugin-framework/datasource"
	"github.com/hashicorp/terraform-plugin-framework/path"
	"github.com/hashicorp/terraform-plugin-framework/provider"
	"github.com/hashicorp/terraform-plugin-framework/provider/schema"
	"github.com/hashicorp/terraform-plugin-framework/resource"
	"github.com/hashicorp/terraform-plugin-framework/types"

	"github.com/run4w4y/buh/terraform-provider-buh/internal/client"
)

var _ provider.Provider = &BuhProvider{}

type BuhProvider struct {
	version string
}

type buhProviderModel struct {
	Endpoint types.String `tfsdk:"endpoint"`
	ApiToken types.String `tfsdk:"api_token"`
}

func New(version string) func() provider.Provider {
	return func() provider.Provider {
		return &BuhProvider{version: version}
	}
}

func (p *BuhProvider) Metadata(_ context.Context, _ provider.MetadataRequest, resp *provider.MetadataResponse) {
	resp.TypeName = "buh"
	resp.Version = p.version
}

func (p *BuhProvider) Schema(_ context.Context, _ provider.SchemaRequest, resp *provider.SchemaResponse) {
	resp.Schema = schema.Schema{
		Description: "Manage buh edge VPN nodes, overrides, routing rule sets, rule bundles, and devices.",
		Attributes: map[string]schema.Attribute{
			"endpoint": schema.StringAttribute{
				Optional:    true,
				Description: "Base URL of the buh control plane (or BUH_ENDPOINT env var).",
			},
			"api_token": schema.StringAttribute{
				Optional:    true,
				Sensitive:   true,
				Description: "Bearer token for /api/v1 authentication (or BUH_API_TOKEN env var).",
			},
		},
	}
}

func (p *BuhProvider) Configure(ctx context.Context, req provider.ConfigureRequest, resp *provider.ConfigureResponse) {
	var config buhProviderModel
	resp.Diagnostics.Append(req.Config.Get(ctx, &config)...)
	if resp.Diagnostics.HasError() {
		return
	}

	if config.Endpoint.IsUnknown() {
		resp.Diagnostics.AddAttributeError(
			path.Root("endpoint"),
			"Unknown buh endpoint",
			"The provider cannot create a buh API client with an unknown endpoint value.",
		)
	}

	if config.ApiToken.IsUnknown() {
		resp.Diagnostics.AddAttributeError(
			path.Root("api_token"),
			"Unknown buh API token",
			"The provider cannot create a buh API client with an unknown api_token value.",
		)
	}

	if resp.Diagnostics.HasError() {
		return
	}

	endpoint := strings.TrimSpace(os.Getenv("BUH_ENDPOINT"))
	if !config.Endpoint.IsNull() {
		endpoint = strings.TrimSpace(config.Endpoint.ValueString())
	}

	apiToken := strings.TrimSpace(os.Getenv("BUH_API_TOKEN"))
	if !config.ApiToken.IsNull() {
		apiToken = strings.TrimSpace(config.ApiToken.ValueString())
	}

	if endpoint == "" {
		resp.Diagnostics.AddAttributeError(
			path.Root("endpoint"),
			"Missing buh endpoint",
			"Set `endpoint` in the provider block or export `BUH_ENDPOINT`.",
		)
	}

	if apiToken == "" {
		resp.Diagnostics.AddAttributeError(
			path.Root("api_token"),
			"Missing buh API token",
			"Set `api_token` in the provider block or export `BUH_API_TOKEN`.",
		)
	}

	if resp.Diagnostics.HasError() {
		return
	}

	apiClient, err := client.NewClientWithResponses(
		strings.TrimRight(endpoint, "/"),
		client.WithRequestEditorFn(func(_ context.Context, req *http.Request) error {
			req.Header.Set("Authorization", "Bearer "+apiToken)
			return nil
		}),
	)
	if err != nil {
		resp.Diagnostics.AddError(
			"Unable to create buh API client",
			fmt.Sprintf("Unexpected error constructing API client: %s", err),
		)
		return
	}

	resp.DataSourceData = apiClient
	resp.ResourceData = apiClient
}

func (p *BuhProvider) Resources(_ context.Context) []func() resource.Resource {
	return []func() resource.Resource{
		NewNodeResource,
		NewNodeOverrideResource,
		NewRuleSetResource,
		NewRuleBundleResource,
		NewDeviceResource,
	}
}

func (p *BuhProvider) DataSources(_ context.Context) []func() datasource.DataSource {
	return []func() datasource.DataSource{
		NewNodesDataSource,
	}
}
