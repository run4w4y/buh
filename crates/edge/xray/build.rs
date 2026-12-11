use std::error::Error;

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo:rerun-if-changed=proto");

    let fds = protox::compile(
        [
            "app/proxyman/command/command.proto",
            "proxy/vless/account.proto",
        ],
        ["proto"],
    )?;

    let mut prost_config = tonic_prost_build::Config::new();
    prost_config.enable_type_names();

    tonic_prost_build::configure()
        .build_server(false)
        .build_client(true)
        .compile_fds_with_config(fds, prost_config)?;

    Ok(())
}
