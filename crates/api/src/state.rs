use edge_core::EdgeDispatcher;
use nodes_core::NodeSourceCatalog;
use secrets_core::EnvelopeCipher;
use service::BuhService;
use store_core::Store;

/// Concrete [`BuhService`] specialization associated with an [`ApiState`] implementation.
pub type StateService<S> = BuhService<
    <S as ApiState>::Store,
    <S as ApiState>::Cipher,
    <S as ApiState>::NodeSource,
    <S as ApiState>::EdgeDispatcher,
>;

/// Application state contract consumed by `/api/v1` Axum handlers.
pub trait ApiState: Clone + Send + Sync + 'static {
    type Store: Store + Send + Sync + 'static;
    type Cipher: EnvelopeCipher + Send + Sync + 'static;
    type NodeSource: NodeSourceCatalog + Send + Sync + 'static;
    type EdgeDispatcher: EdgeDispatcher + Send + Sync + 'static;

    fn service(&self) -> &StateService<Self>;
}
