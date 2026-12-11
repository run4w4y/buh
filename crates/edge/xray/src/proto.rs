use prost::Name;

#[allow(clippy::all, dead_code, unused_qualifications)]
pub(crate) mod pb {
    pub mod xray {
        pub mod app {
            pub mod proxyman {
                tonic::include_proto!("xray.app.proxyman");

                pub mod command {
                    tonic::include_proto!("xray.app.proxyman.command");
                }
            }
        }

        pub mod common {
            pub mod geodata {
                tonic::include_proto!("xray.common.geodata");
            }

            pub mod net {
                tonic::include_proto!("xray.common.net");
            }

            pub mod protocol {
                tonic::include_proto!("xray.common.protocol");
            }

            pub mod serial {
                tonic::include_proto!("xray.common.serial");
            }
        }

        pub mod core {
            tonic::include_proto!("xray.core");
        }

        pub mod proxy {
            pub mod vless {
                tonic::include_proto!("xray.proxy.vless");
            }
        }

        pub mod transport {
            pub mod internet {
                tonic::include_proto!("xray.transport.internet");
            }
        }
    }
}

use pb::xray::app::proxyman::command::{AddUserOperation, RemoveUserOperation};
pub(crate) use pb::xray::app::proxyman::command::{
    AlterInboundRequest, GetInboundUserRequest, handler_service_client::HandlerServiceClient,
};
pub(crate) use pb::xray::common::protocol::User as ProtocolUser;
pub(crate) use pb::xray::common::serial::TypedMessage;
pub(crate) use pb::xray::proxy::vless::Account as VlessAccount;

const VLESS_FLOW: &str = "xtls-rprx-vision";

fn pack_typed<M: Name>(msg: &M) -> TypedMessage {
    TypedMessage {
        r#type: M::full_name(),
        value: msg.encode_to_vec(),
    }
}

pub(crate) fn build_add_user_operation(email: &str, uuid: &str) -> TypedMessage {
    let account = VlessAccount {
        id: uuid.to_owned(),
        flow: VLESS_FLOW.to_owned(),
        ..Default::default()
    };

    let op = AddUserOperation {
        user: Some(ProtocolUser {
            level: 0,
            email: email.to_owned(),
            account: Some(pack_typed(&account)),
        }),
    };

    pack_typed(&op)
}

pub(crate) fn build_remove_user_operation(email: &str) -> TypedMessage {
    let op = RemoveUserOperation {
        email: email.to_owned(),
    };

    pack_typed(&op)
}
