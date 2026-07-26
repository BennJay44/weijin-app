mod credentials;
mod gateway;

pub use credentials::{CredentialError, CredentialStore, LocalCredentialStore};
pub use gateway::{AiConclusion, BilibiliGateway, GatewayError, HttpBilibiliGateway, QrPollStatus};
#[cfg(test)]
pub use gateway::{
    AuthenticatedUser, FavouriteFolder, QrLoginSession, RemoteVideoDetail, SubtitleDocument,
};

pub(crate) use credentials::BilibiliCredential;
