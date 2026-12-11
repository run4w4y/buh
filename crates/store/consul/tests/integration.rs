use std::time::Duration;

use store_consul::{ConsulConfig, ConsulStore};
use store_contract::assert_store_contract;
use testcontainers::core::{ContainerPort, WaitFor};
use testcontainers::runners::AsyncRunner;
use testcontainers::{GenericImage, ImageExt};

#[tokio::test]
async fn consul_store_satisfies_contract_against_live_consul() {
    let container = GenericImage::new("hashicorp/consul", "1.21")
        .with_exposed_port(ContainerPort::Tcp(8500))
        .with_wait_for(WaitFor::message_on_stdout("Consul agent running!"))
        .with_cmd(["agent", "-dev", "-client=0.0.0.0"])
        .start()
        .await
        .expect("start Consul dev container");

    let port = container
        .get_host_port_ipv4(8500)
        .await
        .expect("resolve Consul port");

    let config = ConsulConfig::builder()
        .address(format!("http://127.0.0.1:{port}"))
        .prefix("buh-it")
        .build();
    let store = ConsulStore::new(&config).expect("construct ConsulStore");

    // Wait briefly for dev leader election to settle.
    let mut ready = false;
    for _ in 0..30 {
        if store_core::Store::ping(&store).await.is_ok() {
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert!(ready, "Consul dev leader did not become ready");

    assert_store_contract(&store).await;
}
