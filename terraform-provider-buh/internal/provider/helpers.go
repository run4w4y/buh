package provider

import (
	"context"
	"fmt"
	"strings"

	"github.com/hashicorp/terraform-plugin-framework/attr"
	"github.com/hashicorp/terraform-plugin-framework/diag"
	"github.com/hashicorp/terraform-plugin-framework/resource/schema/planmodifier"
	"github.com/hashicorp/terraform-plugin-framework/types"
	"github.com/hashicorp/terraform-plugin-framework/types/basetypes"
	"github.com/hashicorp/terraform-plugin-go/tftypes"

	"github.com/run4w4y/buh/terraform-provider-buh/internal/client"
)

func formatAPIError(action string, status int, errResp *client.ErrorResponse, body []byte) string {
	if errResp != nil && errResp.Message != "" {
		return fmt.Sprintf("%s failed (HTTP %d %s): %s", action, status, errResp.Error, errResp.Message)
	}

	raw := strings.TrimSpace(string(body))
	if raw != "" {
		return fmt.Sprintf("%s failed (HTTP %d): %s", action, status, raw)
	}

	return fmt.Sprintf("%s failed (HTTP %d)", action, status)
}

func stringPtrOrNil(v types.String) *string {
	if v.IsNull() || v.IsUnknown() {
		return nil
	}

	s := v.ValueString()
	return &s
}

func stringValueOrNull(ptr *string) types.String {
	if ptr == nil || *ptr == "" {
		return types.StringNull()
	}

	return types.StringValue(*ptr)
}

func boolPtrOrNil(v types.Bool) *bool {
	if v.IsNull() || v.IsUnknown() {
		return nil
	}

	b := v.ValueBool()
	return &b
}

func boolValueOrNull(ptr *bool) types.Bool {
	if ptr == nil {
		return types.BoolNull()
	}

	return types.BoolValue(*ptr)
}

func uint16PtrOrNil(v types.Int64) *uint16 {
	if v.IsNull() || v.IsUnknown() {
		return nil
	}

	u := uint16(v.ValueInt64())
	return &u
}

func int64ValueOrNullUint16(ptr *uint16) types.Int64 {
	if ptr == nil {
		return types.Int64Null()
	}

	return types.Int64Value(int64(*ptr))
}

func stringSliceFromList(ctx context.Context, list types.List, diags *diag.Diagnostics) []string {
	if list.IsNull() || list.IsUnknown() {
		return []string{}
	}

	var out []string
	diags.Append(list.ElementsAs(ctx, &out, false)...)
	if out == nil {
		return []string{}
	}

	return out
}

func listFromStringSlice(ctx context.Context, items []string, diags *diag.Diagnostics) types.List {
	if items == nil {
		items = []string{}
	}

	list, d := types.ListValueFrom(ctx, types.StringType, items)
	diags.Append(d...)
	return list
}

// dslStringType is a custom Terraform string type that ignores surrounding
// whitespace/trailing newlines when comparing HCL heredocs against canonical DSL.
var (
	_ basetypes.StringTypable                    = dslStringType{}
	_ basetypes.StringValuableWithSemanticEquals = dslStringValue{}
)

type dslStringType struct {
	basetypes.StringType
}

func (t dslStringType) Equal(o attr.Type) bool {
	other, ok := o.(dslStringType)
	if !ok {
		return false
	}

	return t.StringType.Equal(other.StringType)
}

func (t dslStringType) String() string {
	return "dslStringType"
}

func (t dslStringType) ValueFromString(_ context.Context, in basetypes.StringValue) (basetypes.StringValuable, diag.Diagnostics) {
	return dslStringValue{StringValue: in}, nil
}

func (t dslStringType) ValueFromTerraform(ctx context.Context, in tftypes.Value) (attr.Value, error) {
	attrValue, err := t.StringType.ValueFromTerraform(ctx, in)
	if err != nil {
		return nil, err
	}

	stringValue, ok := attrValue.(basetypes.StringValue)
	if !ok {
		return nil, fmt.Errorf("unexpected value type %T", attrValue)
	}

	stringValuable, diags := t.ValueFromString(ctx, stringValue)
	if diags.HasError() {
		return nil, fmt.Errorf("failed converting DSL string value: %v", diags)
	}

	return stringValuable, nil
}

func (t dslStringType) ValueType(_ context.Context) attr.Value {
	return dslStringValue{}
}

type dslStringValue struct {
	basetypes.StringValue
}

func (v dslStringValue) Equal(o attr.Value) bool {
	other, ok := o.(dslStringValue)
	if !ok {
		return false
	}

	return v.StringValue.Equal(other.StringValue)
}

func (v dslStringValue) Type(_ context.Context) attr.Type {
	return dslStringType{}
}

func (v dslStringValue) StringSemanticEquals(_ context.Context, newValuable basetypes.StringValuable) (bool, diag.Diagnostics) {
	newVal, ok := newValuable.(dslStringValue)
	if !ok {
		return false, nil
	}

	return normalizeDSLWhitespace(v.ValueString()) == normalizeDSLWhitespace(newVal.ValueString()), nil
}

func newDSLStringValue(s string) dslStringValue {
	return dslStringValue{StringValue: types.StringValue(s)}
}

// normalizeDSLWhitespace strips `#` comments and collapses unquoted whitespace
// runs so HCL heredoc indentation, inline comments, trailing newlines, and
// 80-column canonical wrapping do not trigger spurious diffs.
func normalizeDSLWhitespace(s string) string {
	var b strings.Builder
	b.Grow(len(s))

	inQuote := false
	escaped := false
	inComment := false
	pendingSpace := false

	for _, r := range strings.TrimSpace(s) {
		if inComment {
			if r == '\n' || r == '\r' {
				inComment = false
				pendingSpace = true
			}
			continue
		}

		if inQuote {
			b.WriteRune(r)
			if escaped {
				escaped = false
			} else if r == '\\' {
				escaped = true
			} else if r == '"' {
				inQuote = false
			}
			continue
		}

		if r == '#' {
			inComment = true
			pendingSpace = true
			continue
		}

		if r == '"' {
			if pendingSpace {
				if b.Len() > 0 {
					b.WriteByte(' ')
				}
				pendingSpace = false
			}
			inQuote = true
			b.WriteRune(r)
			continue
		}

		if r == ' ' || r == '\t' || r == '\n' || r == '\r' {
			pendingSpace = true
			continue
		}

		if pendingSpace {
			if b.Len() > 0 {
				b.WriteByte(' ')
			}
			pendingSpace = false
		}

		b.WriteRune(r)
	}

	return b.String()
}

func preserveSemanticDSL(planned dslStringValue, apiDSL string) dslStringValue {
	if !planned.IsNull() && !planned.IsUnknown() {
		if normalizeDSLWhitespace(planned.ValueString()) == normalizeDSLWhitespace(apiDSL) {
			return planned
		}
	}

	return newDSLStringValue(apiDSL)
}

type dslSemanticPlanModifier struct{}

func useStateIfSemanticallyEqualDSL() planmodifier.String {
	return dslSemanticPlanModifier{}
}

func (m dslSemanticPlanModifier) Description(_ context.Context) string {
	return "Suppresses plan diffs when DSL rules differ only in unquoted whitespace or line wrapping."
}

func (m dslSemanticPlanModifier) MarkdownDescription(ctx context.Context) string {
	return m.Description(ctx)
}

func (m dslSemanticPlanModifier) PlanModifyString(_ context.Context, req planmodifier.StringRequest, resp *planmodifier.StringResponse) {
	if req.StateValue.IsNull() || req.StateValue.IsUnknown() || req.PlanValue.IsNull() || req.PlanValue.IsUnknown() {
		return
	}

	if normalizeDSLWhitespace(req.StateValue.ValueString()) == normalizeDSLWhitespace(req.PlanValue.ValueString()) {
		resp.PlanValue = req.StateValue
	}
}
