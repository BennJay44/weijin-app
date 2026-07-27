use chrono::{DateTime, Utc};
use serde::Deserialize;

use crate::domain::{ContentPlatform, ImportedContent};

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct XhsDomNote {
    pub href: String,
    pub title: String,
    #[serde(default)]
    pub creator: String,
    #[serde(default)]
    pub cover_url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct XhsItems {
    pub items: Vec<ImportedContent>,
    pub skipped_count: usize,
}

pub fn normalize_dom_notes(notes: Vec<XhsDomNote>, observed_at: DateTime<Utc>) -> XhsItems {
    let mut items = Vec::new();
    let mut skipped_count = 0;
    for note in notes {
        match normalize_dom_note(note, observed_at) {
            Some(item) => items.push(item),
            None => skipped_count += 1,
        }
    }
    XhsItems {
        items,
        skipped_count,
    }
}

fn normalize_dom_note(note: XhsDomNote, observed_at: DateTime<Utc>) -> Option<ImportedContent> {
    let parsed = reqwest::Url::parse(&note.href).ok()?;
    let segments = parsed.path_segments()?.collect::<Vec<_>>();
    let external_id = segments
        .iter()
        .enumerate()
        .find_map(|(index, segment)| match *segment {
            "explore" | "item" => segments.get(index + 1).copied(),
            _ => None,
        })
        .or_else(|| {
            (segments.first() == Some(&"user")
                && segments.get(1) == Some(&"profile")
                && segments.len() >= 4)
                .then(|| segments[3])
        })
        .map(str::trim)
        .filter(|value| !value.is_empty())?
        .to_owned();
    let title = note.title.trim();
    if title.is_empty() {
        return None;
    }
    let platform_tags = title
        .split('#')
        .skip(1)
        .filter_map(|value| value.split_whitespace().next())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .take(12)
        .map(ToOwned::to_owned)
        .collect();
    let creator = if note.creator.trim().is_empty() {
        "小红书作者".to_owned()
    } else {
        note.creator.trim().to_owned()
    };
    Some(ImportedContent {
        platform: ContentPlatform::Xiaohongshu,
        external_id: external_id.clone(),
        canonical_url: format!("https://www.xiaohongshu.com/explore/{external_id}"),
        title: title.to_owned(),
        creator,
        cover_url: note.cover_url.filter(|url| url.starts_with("http")),
        duration_seconds: 0,
        description: title.to_owned(),
        platform_tags,
        saved_at: observed_at,
        progress_seconds: 0,
        progress_ratio: 0.0,
    })
}

pub fn navigate_to_profile_script() -> &'static str {
    r#"(() => {
      const current = location.pathname;
      if (current.includes('/user/profile/')) return 'profile';
      const links = Array.from(document.querySelectorAll('a[href*="/user/profile/"]'));
      const own = links.find((link) => {
        const text = (link.textContent || '').trim();
        const rect = link.getBoundingClientRect();
        return (text === '我' || text === '我的') && rect.width > 0 && rect.height > 0;
      }) || links.find((link) => link.getBoundingClientRect().width > 0);
      if (!own) return 'profile_link_missing';
      location.href = own.href;
      return 'navigating';
    })()"#
}

pub fn select_collection_tab_script() -> &'static str {
    r#"(() => {
      const candidates = Array.from(document.querySelectorAll('[role="tab"], button, a, span, div'));
      const tab = candidates.find((node) => {
        const text = (node.textContent || '').trim();
        const rect = node.getBoundingClientRect();
        const groupText = (node.parentElement?.textContent || '').replace(/\s+/g, '');
        return (text === '收藏' || text === '收藏夹') &&
          groupText.includes('笔记') && groupText.includes('点赞') &&
          rect.width > 0 && rect.height > 0 && rect.top >= 0 && rect.top < 650;
      });
      if (!tab) return 'collection_tab_missing';
      const target = tab.closest('[role="tab"], button, a') || tab;
      target.click();
      return 'selected';
    })()"#
}

pub fn begin_collection_scan_script() -> &'static str {
    r#"(() => {
      window.__biliRecallXhsNotes = new Map();
      window.__biliRecallXhsStable = 0;
      window.__biliRecallXhsLastSize = 0;
      const match = (document.body?.innerText || '').match(/笔记\s*[・·]\s*(\d+)/);
      window.__biliRecallXhsExpected = match ? Number(match[1]) : 0;
      return window.__biliRecallXhsExpected;
    })()"#
}

pub fn scan_and_scroll_script() -> &'static str {
    r#"(() => {
      const store = window.__biliRecallXhsNotes || new Map();
      const anchors = Array.from(document.querySelectorAll(
        'a[href*="/explore/"], a[href*="/discovery/item/"], a[href*="/user/profile/"]'
      )).filter((anchor) => {
        const rect = anchor.getBoundingClientRect();
        return rect.width > 0 && rect.height > 0;
      });
      for (const anchor of anchors) {
        let url;
        try { url = new URL(anchor.href, location.origin); } catch (_) { continue; }
        if (url.hostname !== 'www.xiaohongshu.com' && url.hostname !== 'xiaohongshu.com') continue;
        const parts = url.pathname.split('/').filter(Boolean);
        const marker = parts.findIndex((part) => part === 'explore' || part === 'item');
        const profileNote = parts[0] === 'user' && parts[1] === 'profile' && parts.length >= 4;
        const noteId = marker >= 0 ? parts[marker + 1] : (profileNote ? parts[3] : '');
        if (!noteId) continue;
        let card = anchor;
        for (let depth = 0; depth < 7 && card.parentElement; depth += 1) {
          card = card.parentElement;
          const author = Array.from(card.querySelectorAll('a[href*="/user/profile/"]'))
            .find((link) => {
              try {
                const path = new URL(link.href, location.origin).pathname.split('/').filter(Boolean);
                return path[0] === 'user' && path[1] === 'profile' && path.length === 3;
              } catch (_) {
                return false;
              }
            });
          const noteLinks = card.querySelectorAll(
            'a[href*="/explore/"], a[href*="/discovery/item/"], a[href*="/user/profile/"]'
          );
          if (author && noteLinks.length <= 4) break;
        }
        const image = card.querySelector('img') || anchor.querySelector('img');
        const sameNoteLinks = Array.from(card.querySelectorAll(
          'a[href*="/explore/"], a[href*="/discovery/item/"], a[href*="/user/profile/"]'
        )).filter((link) => {
          try {
            const linkUrl = new URL(link.href, location.origin);
            return linkUrl.pathname.includes(noteId);
          } catch (_) {
            return false;
          }
        });
        const titleLink = sameNoteLinks
          .map((link) => ({ link, text: (link.textContent || '').replace(/\s+/g, ' ').trim() }))
          .filter((entry) => entry.text.length > 0)
          .sort((left, right) => right.text.length - left.text.length)[0];
        const titleNode = card.querySelector('[class*="title"], [class*="desc"]');
        const authorLink = Array.from(card.querySelectorAll('a[href*="/user/profile/"]'))
          .find((link) => {
            try {
              const path = new URL(link.href, location.origin).pathname.split('/').filter(Boolean);
              return path[0] === 'user' && path[1] === 'profile' && path.length === 3;
            } catch (_) {
              return false;
            }
          });
        const title = (
          titleLink?.text || titleNode?.textContent || image?.alt ||
          anchor.getAttribute('title') || anchor.textContent || ''
        ).replace(/\s+/g, ' ').trim();
        if (!title) continue;
        const previous = store.get(noteId) || {};
        const creator = (authorLink?.textContent || '').replace(/\s+/g, ' ').trim();
        store.set(noteId, {
          href: url.origin + '/explore/' + noteId,
          title: title.length >= (previous.title || '').length ? title : previous.title,
          creator: creator || previous.creator || '',
          coverUrl: image?.currentSrc || image?.src || previous.coverUrl || null,
        });
      }
      window.__biliRecallXhsNotes = store;
      const size = store.size;
      window.__biliRecallXhsStable =
        size === window.__biliRecallXhsLastSize ? (window.__biliRecallXhsStable || 0) + 1 : 0;
      window.__biliRecallXhsLastSize = size;
      const viewportStep = Math.max(Math.floor(window.innerHeight * 0.8), 480);
      const maxTop = Math.max(document.documentElement.scrollHeight - window.innerHeight, 0);
      const nextTop = Math.min(window.scrollY + viewportStep, maxTop);
      window.scrollTo({ top: nextTop, behavior: 'auto' });
      return {
        size,
        stable: window.__biliRecallXhsStable,
        expected: window.__biliRecallXhsExpected || 0,
      };
    })()"#
}

pub fn collection_result_script() -> &'static str {
    r#"(() => Array.from((window.__biliRecallXhsNotes || new Map()).values()))()"#
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_note_to_query_free_official_url() {
        let result = normalize_dom_notes(
            vec![XhsDomNote {
                href: "https://www.xiaohongshu.com/explore/abc123?xsec_token=secret".to_owned(),
                title: "一条图文笔记 #产品 #设计".to_owned(),
                creator: "作者".to_owned(),
                cover_url: Some("https://sns.example/cover.webp".to_owned()),
            }],
            Utc::now(),
        );
        assert_eq!(result.items.len(), 1);
        assert_eq!(
            result.items[0].canonical_url,
            "https://www.xiaohongshu.com/explore/abc123"
        );
        assert_eq!(result.items[0].platform_tags, vec!["产品", "设计"]);
    }

    #[test]
    fn skips_non_note_links_and_empty_titles() {
        let observed_at = Utc::now();
        let result = normalize_dom_notes(
            vec![
                XhsDomNote {
                    href: "https://www.xiaohongshu.com/user/profile/123".to_owned(),
                    title: "个人主页".to_owned(),
                    creator: String::new(),
                    cover_url: None,
                },
                XhsDomNote {
                    href: "https://www.xiaohongshu.com/explore/note1".to_owned(),
                    title: " ".to_owned(),
                    creator: String::new(),
                    cover_url: None,
                },
            ],
            observed_at,
        );
        assert!(result.items.is_empty());
        assert_eq!(result.skipped_count, 2);
    }

    #[test]
    fn normalizes_profile_card_links() {
        let result = normalize_dom_notes(
            vec![XhsDomNote {
                href: "https://www.xiaohongshu.com/user/profile/user1/note2?xsec_source=pc_user"
                    .to_owned(),
                title: "收藏页笔记".to_owned(),
                creator: "作者甲".to_owned(),
                cover_url: None,
            }],
            Utc::now(),
        );
        assert_eq!(result.items[0].external_id, "note2");
    }

    #[test]
    fn collection_scan_uses_incremental_non_animated_scroll() {
        let script = scan_and_scroll_script();
        assert!(script.contains("window.scrollY + viewportStep"));
        assert!(script.contains("behavior: 'auto'"));
        assert!(!script.contains("behavior: 'smooth'"));
    }
}
