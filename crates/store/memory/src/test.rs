use crate::MemoryStore;

#[tokio::test]
async fn memory_store_satisfies_contract() {
    let store = MemoryStore::new();
    store_contract::assert_store_contract(&store).await;
}
