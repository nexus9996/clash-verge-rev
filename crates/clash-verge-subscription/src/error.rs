#[derive(Debug, thiserror::Error)]
pub enum SubscriptionError {
    #[error("the remote profile data is invalid yaml")]
    InvalidYaml(#[source] clash_verge_yaml::Error),
    #[error("profile does not contain `proxies` or `proxy-providers`")]
    MissingProviders,
}
