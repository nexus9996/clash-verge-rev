use crate::seq::SeqMap;
use clash_verge_yaml::Mapping;
use std::sync::Arc;
use tristr::alias::String;

/// One override chain entry: a profile file's parsed contents plus the uid it came from.
#[derive(Debug, Clone)]
pub struct ChainItem {
    pub uid: String,
    pub data: ChainType,
}

#[derive(Debug, Clone)]
pub enum ChainType {
    Merge(Arc<Mapping>),
    Script(String),
    Rules(SeqMap),
    Proxies(SeqMap),
    Groups(SeqMap),
}
