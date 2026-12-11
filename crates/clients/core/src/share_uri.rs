use domain::NodeConfig;

use crate::RenderContext;

/// Builds newline-separated `vless://` (REALITY) and `hy2://` / `hysteria2://` share links
/// for all compatible enabled nodes.
pub fn build_share_uris(
    nodes: &[&NodeConfig],
    ctx: &RenderContext<'_>,
    hy2_scheme: &str,
) -> Vec<String> {
    let mut links = Vec::with_capacity(nodes.len() * 2);

    for node in nodes {
        let code = node.code.to_ascii_uppercase();
        let host = format_uri_host(&node.address);

        if let Some(hysteria) = &node.hysteria {
            let auth = format!("{}:{}", ctx.device_name, ctx.hysteria_password);
            let encoded_auth = urlencoding::encode(&auth);
            let sni = urlencoding::encode(&hysteria.sni);
            let obfs_pw = urlencoding::encode(ctx.hysteria_obfs_password);
            let raw_label = format!("HY2-{code}");
            let label = urlencoding::encode(&raw_label);

            links.push(format!(
                "{hy2_scheme}://{encoded_auth}@{host}:{}?sni={sni}&obfs=salamander&obfs-password={obfs_pw}&alpn=h3#{label}",
                hysteria.port,
            ));
        }

        if let Some(xray) = &node.xray {
            let sni = urlencoding::encode(&xray.sni);
            let fp = urlencoding::encode(&xray.fingerprint);
            let pbk = urlencoding::encode(ctx.xray_public_key);
            let sid = urlencoding::encode(ctx.xray_short_id);
            let raw_label = format!("XRAY-{code}");
            let label = urlencoding::encode(&raw_label);

            links.push(format!(
                "vless://{}@{host}:{}?encryption=none&flow=xtls-rprx-vision&security=reality&sni={sni}&fp={fp}&pbk={pbk}&sid={sid}&type=tcp#{label}",
                ctx.xray_uuid, xray.port,
            ));
        }
    }

    links
}

fn format_uri_host(address: &str) -> String {
    if address.contains(':') && !address.starts_with('[') {
        format!("[{address}]")
    } else {
        address.to_owned()
    }
}
