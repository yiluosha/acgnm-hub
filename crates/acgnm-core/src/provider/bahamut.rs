//! 巴哈姆特動畫瘋.
//!
//! The site requires watching its ads and protects its streams. Extracting the stream for a third-party
//! player would bypass that, so this provider deliberately does not do it: "playing" opens the official
//! episode page in an in-app web window (ads and all). Progress, ratings and comments are still recorded
//! in the library.

use super::*;

pub struct Bahamut;

impl Provider for Bahamut {
    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: "bahamut".into(),
            name: "巴哈姆特動畫瘋".into(),
            can_list: false,
            can_search: false,
            can_download: false,
            note: "以官方網頁視窗播放（需看廣告），不抓取串流。集數、評分、留言照常記錄在作品庫。".into(),
        }
    }
    fn can_handle(&self, url: &str) -> bool {
        url.contains("ani.gamer.com.tw")
    }
    fn resolve(&self, url: &str) -> Result<Playable> {
        Ok(Playable { uri: url.into(), title: String::new(), headers: vec![], external_page: true })
    }
}
