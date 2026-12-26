//! A video's comments and their replies, to read. Every list has a token of its own that asks
//! the site's `next` for the next part of it.
//!
//! The reading follows Linen's (crates/core/src/yt.rs, GPL-3.0-or-later) and ytm-rs's
//! (src/ui/comments.rs): the words come apart from the list, which points to them by key.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use crate::browse::{Piece, body, find, pieces, text};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Comment {
    pub id: String,
    /// "@name", their channel, and its picture.
    pub author: String,
    pub channel_id: String,
    pub avatar: Option<String>,
    /// "3 days ago (edited)".
    pub when: String,
    pub text: Vec<Piece>,
    /// "1.2K"; empty for none.
    pub likes: String,
    pub replies: String,
    /// Asks for the replies.
    pub thread: Option<String>,
    /// Written, pinned or hearted by whose video it is.
    pub creator: bool,
    pub pinned: bool,
    pub hearted: bool,
}

/// Some of a list; `more` asks for the next.
#[derive(Clone, Debug, Default)]
pub struct Part {
    pub list: Vec<Comment>,
    pub more: Option<String>,
    /// How many there are, and the tokens for the top ones and the newest: only a list's start
    /// has them.
    pub count: String,
    pub sorts: Option<[String; 2]>,
}

/// Where a video's comments start.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Start {
    pub token: Option<String>,
    pub count: String,
    /// What YouTube says in their place: that they're turned off.
    pub instead: String,
}

pub async fn get(http: &reqwest::Client, token: &str, video: &str) -> anyhow::Result<Part> {
    Ok(read(&crate::yt::post(http, "next", &body(json!({"continuation": token}))).await?, video))
}

fn token(v: &Value) -> Option<String> {
    find(v, "continuationCommand").iter().find_map(|c| c["token"].as_str()).map(str::to_owned)
}

/// Out of what the site says about a video.
pub fn start(answer: &Value) -> Start {
    let mut out = Start::default();
    let panels = find(answer, "engagementPanelSectionListRenderer");
    if let Some(p) = panels.iter().find(|p| p["panelIdentifier"] == "engagement-panel-comments-section") {
        out.count = text(&p["header"]["engagementPanelTitleHeaderRenderer"]["contextualInfo"]);
        out.token = token(&p["content"]);
    }
    for s in find(answer, "itemSectionRenderer").iter().filter(|s| s["sectionIdentifier"] == "comment-item-section" || s["sectionIdentifier"] == "comments-entry-point") {
        out.token = out.token.take().or_else(|| if s["sectionIdentifier"] == "comment-item-section" { token(s) } else { None });
        if let Some(m) = find(s, "messageRenderer").first() {
            out.instead = text(&m["text"]);
        }
    }
    out
}

fn read(answer: &Value, video: &str) -> Part {
    let (mut said, mut hearts) = (HashMap::new(), HashSet::new());
    for m in answer["frameworkUpdates"]["entityBatchUpdate"]["mutations"].as_array().into_iter().flatten() {
        let p = &m["payload"];
        let Some(key) = m["entityKey"].as_str().or(p["commentEntityPayload"]["key"].as_str()).or(p["engagementToolbarStateEntityPayload"]["key"].as_str()) else { continue };
        if p["commentEntityPayload"].is_object() {
            said.insert(key, &p["commentEntityPayload"]);
        }
        if p["engagementToolbarStateEntityPayload"]["heartState"] == "TOOLBAR_HEART_STATE_HEARTED" {
            hearts.insert(key);
        }
    }
    let one = |vm: &Value, thread: Option<String>| -> Option<Comment> {
        let vm = if vm["commentKey"].is_null() { &vm["commentViewModel"] } else { vm };
        let e = said.get(vm["commentKey"].as_str()?)?;
        let line = |v: &Value| v.as_str().unwrap_or_default().trim().to_owned();
        let mut words = pieces(&e["properties"]["content"], video);
        // Unseen marks around names, which some fonts draw as boxes.
        words.iter_mut().for_each(|(t, _)| t.retain(|c| c != '\u{200b}'));
        words.retain(|(t, _)| !t.is_empty());
        let replies = line(&e["toolbar"]["replyCount"]);
        Some(Comment {
            id: line(&e["properties"]["commentId"]),
            author: line(&e["author"]["displayName"]),
            channel_id: line(&e["author"]["channelId"]),
            avatar: e["author"]["avatarThumbnailUrl"].as_str().filter(|u| u.starts_with("https://")).map(str::to_owned),
            when: line(&e["properties"]["publishedTime"]),
            text: words,
            likes: Some(line(&e["toolbar"]["likeCountNotliked"])).filter(|l| l != "0").unwrap_or_default(),
            replies: if replies == "0" { String::new() } else { replies },
            thread,
            creator: e["author"]["isCreator"].as_bool().unwrap_or(false),
            pinned: vm["pinnedText"].is_string() || vm["pinnedText"].is_object(),
            hearted: vm["toolbarStateKey"].as_str().is_some_and(|k| hearts.contains(k)),
        })
    };
    let mut out = Part::default();
    let ends = answer["onResponseReceivedEndpoints"].as_array().into_iter().flatten();
    let items = ends.flat_map(|e| ["reloadContinuationItemsCommand", "appendContinuationItemsAction"].map(|k| &e[k]["continuationItems"])).filter_map(Value::as_array).flatten();
    for item in items {
        let (thread, h) = (&item["commentThreadRenderer"], &item["commentsHeaderRenderer"]);
        if thread.is_object() {
            out.list.extend(one(&thread["commentViewModel"], token(&thread["replies"])));
            continue;
        }
        if h.is_object() {
            // "1,234 Comments", or the number alone.
            out.count = text(&h["countText"]).split_whitespace().next().unwrap_or_default().to_owned();
            let sorts: Vec<String> = h["sortMenu"]["sortFilterSubMenuRenderer"]["subMenuItems"].as_array().into_iter().flatten().filter_map(|i| token(&i["serviceEndpoint"])).collect();
            out.sorts = <[String; 2]>::try_from(sorts).ok();
            continue;
        }
        if item["commentViewModel"].is_object() {
            out.list.extend(one(&item["commentViewModel"], None));
        } else if item["continuationItemRenderer"].is_object() {
            out.more = token(item);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browse::Goes;

    fn words(key: &str, text: &str, likes: &str) -> Value {
        json!({"entityKey": key, "payload": {"commentEntityPayload": {"key": key,
            "properties": {"commentId": format!("id-{key}"), "content": {"content": text, "commandRuns": [{"startIndex": 0, "length": 4, "onTap": {"innertubeCommand": {"watchEndpoint": {"videoId": "me", "startTimeSeconds": 90}}}}]}, "publishedTime": "3 days ago"},
            "author": {"displayName": "@someone", "channelId": "UCs", "avatarThumbnailUrl": "https://yt3.ggpht.com/a", "isCreator": key == "k2"},
            "toolbar": {"likeCountNotliked": likes, "replyCount": "2"}}}})
    }

    #[test]
    fn a_first_part_has_the_comments_the_count_and_the_sorts() {
        let go = |t: &str| json!({"continuationEndpoint": {"continuationCommand": {"token": t}}});
        let answer = json!({
            "onResponseReceivedEndpoints": [
                {"reloadContinuationItemsCommand": {"continuationItems": [{"commentsHeaderRenderer": {"countText": {"runs": [{"text": "1,234"}, {"text": " Comments"}]}, "sortMenu": {"sortFilterSubMenuRenderer": {"subMenuItems": [{"serviceEndpoint": {"continuationCommand": {"token": "top"}}}, {"serviceEndpoint": {"continuationCommand": {"token": "new"}}}]}}}}]}},
                {"reloadContinuationItemsCommand": {"continuationItems": [
                    {"commentThreadRenderer": {"commentViewModel": {"commentViewModel": {"commentKey": "k1", "toolbarStateKey": "s1", "pinnedText": "Pinned by x"}}, "replies": {"commentRepliesRenderer": {"subThreads": [{"continuationItemRenderer": go("replies")}]}}}},
                    {"commentThreadRenderer": {"commentViewModel": {"commentViewModel": {"commentKey": "k2", "toolbarStateKey": "s2"}}}},
                    {"commentThreadRenderer": {"commentViewModel": {"commentViewModel": {"commentKey": "unknown"}}}},
                    {"continuationItemRenderer": go("next")},
                ]}},
            ],
            "frameworkUpdates": {"entityBatchUpdate": {"mutations": [words("k1", "1:30 here\u{200b}", "12"), words("k2", "Hi", "0"), {"entityKey": "s1", "payload": {"engagementToolbarStateEntityPayload": {"key": "s1", "heartState": "TOOLBAR_HEART_STATE_HEARTED"}}}]}},
        });
        let p = read(&answer, "me");
        assert_eq!((p.count.as_str(), p.more.as_deref(), p.list.len()), ("1,234", Some("next"), 2));
        assert_eq!(p.sorts, Some(["top".to_owned(), "new".to_owned()]));
        let c = &p.list[0];
        assert_eq!((c.author.as_str(), c.likes.as_str(), c.thread.as_deref(), c.pinned, c.hearted, c.creator), ("@someone", "12", Some("replies"), true, true, false));
        assert_eq!(c.text, [("1:30".to_owned(), Some(Goes::Time(90.0))), (" here".to_owned(), None)]);
        let c = &p.list[1];
        assert_eq!((c.likes.as_str(), c.thread.as_deref(), c.pinned, c.hearted, c.creator), ("", None, false, false, true));
    }

    #[test]
    fn replies_go_on_behind_a_button() {
        let answer = json!({
            "onResponseReceivedEndpoints": [{"appendContinuationItemsAction": {"continuationItems": [
                {"commentViewModel": {"commentKey": "k1"}},
                {"continuationItemRenderer": {"button": {"buttonRenderer": {"command": {"continuationCommand": {"token": "more"}}}}}},
            ]}}],
            "frameworkUpdates": {"entityBatchUpdate": {"mutations": [words("k1", "Reply", "")]}},
        });
        let p = read(&answer, "me");
        assert_eq!((p.list.len(), p.more.as_deref(), p.sorts), (1, Some("more"), None));
    }

    #[test]
    fn where_they_start_or_that_theyre_off() {
        let on = json!({"engagementPanels": [{"engagementPanelSectionListRenderer": {"panelIdentifier": "engagement-panel-comments-section", "header": {"engagementPanelTitleHeaderRenderer": {"contextualInfo": {"runs": [{"text": "5.4M"}]}}}, "content": {"x": {"continuationCommand": {"token": "go"}}}}}]});
        assert_eq!(start(&on), Start { token: Some("go".into()), count: "5.4M".into(), instead: String::new() });
        let older = json!({"contents": [{"itemSectionRenderer": {"sectionIdentifier": "comment-item-section", "contents": [{"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": "go"}}}}]}}]});
        assert_eq!(start(&older).token.as_deref(), Some("go"));
        let off = json!({"contents": [{"itemSectionRenderer": {"sectionIdentifier": "comments-entry-point", "contents": [{"messageRenderer": {"text": {"runs": [{"text": "Comments are turned off."}]}}}]}}]});
        assert_eq!(start(&off), Start { token: None, count: String::new(), instead: "Comments are turned off.".into() });
        assert_eq!(start(&json!({})), Start::default());
    }
}
