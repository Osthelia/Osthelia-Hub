// Osthelia-Hub — notifications/validate
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Port of `validate.ts`. The order of the checks decides which error code is returned.
//!
//! JavaScript behaviours kept on purpose: lengths count UTF-16 units, an explicit `null` is a
//! present value, and an array passes an "is an object" check.

use domain::{Content, DirectMessage, Embed, EmbedField};
use serde_json::{Map, Value};
use url::Url;

use crate::{blocks, timestamp::is_iso8601};

const MAX_MESSAGE_LENGTH: usize = 1900;
const MAX_IMAGES: usize = 4;

const MAX_EMBED_TITLE_LENGTH: usize = 256;
const MAX_EMBED_DESCRIPTION_LENGTH: usize = 4096;
const MAX_EMBED_FIELDS: usize = 25;
const MAX_EMBED_FIELD_NAME_LENGTH: usize = 256;
const MAX_EMBED_FIELD_VALUE_LENGTH: usize = 1024;
const MAX_EMBED_FOOTER_LENGTH: usize = 2048;
const MAX_EMBED_AUTHOR_NAME_LENGTH: usize = 256;
const MAX_EMBED_TOTAL_LENGTH: usize = 6000;
const MAX_COLOR: f64 = 16_777_215.0;

pub(crate) type Code = &'static str;

/// Properties of a value that JavaScript would call an object.
pub(crate) struct Object<'a>(Option<&'a Map<String, Value>>);

impl<'a> Object<'a> {
    pub(crate) fn new(value: &'a Value, code: Code) -> Result<Self, Code> {
        match value {
            Value::Object(map) => Ok(Self(Some(map))),
            Value::Array(_) => Ok(Self(None)),
            _ => Err(code),
        }
    }

    pub(crate) fn get(&self, key: &str) -> Option<&'a Value> {
        self.0.and_then(|map| map.get(key))
    }
}

/// Same whitespace set as JavaScript's `trim`.
pub(crate) fn is_blank(value: &str) -> bool {
    value
        .chars()
        .all(|c| c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}'))
}

pub(crate) fn length(value: &str) -> usize {
    value.encode_utf16().count()
}

pub(crate) fn non_empty(value: Option<&Value>, max: usize, code: Code) -> Result<String, Code> {
    value
        .and_then(Value::as_str)
        .filter(|v| !is_blank(v) && length(v) <= max)
        .map(str::to_owned)
        .ok_or(code)
}

pub(crate) fn https_url(value: Option<&Value>, code: Code) -> Result<String, Code> {
    value
        .and_then(Value::as_str)
        .filter(|v| Url::parse(v).is_ok_and(|url| url.scheme() == "https"))
        .map(str::to_owned)
        .ok_or(code)
}

pub(crate) fn https_urls(
    value: Option<&Value>,
    min: usize,
    max: usize,
    code: Code,
) -> Result<Vec<String>, Code> {
    let items = value
        .and_then(Value::as_array)
        .filter(|items| (min..=max).contains(&items.len()))
        .ok_or(code)?;
    items
        .iter()
        .map(|item| https_url(Some(item), code))
        .collect()
}

pub(crate) fn color(value: &Value, code: Code) -> Result<u32, Code> {
    value
        .as_f64()
        .filter(|n| n.fract() == 0.0 && (0.0..=MAX_COLOR).contains(n))
        // Exact: an integer within the range checked above.
        .map(|n| n as u32)
        .ok_or(code)
}

pub(crate) fn snowflake(value: Option<&Value>, code: Code) -> Result<String, Code> {
    value
        .and_then(Value::as_str)
        .filter(|id| (17..=20).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit()))
        .map(str::to_owned)
        .ok_or(code)
}

pub(crate) fn boolean(value: Option<&Value>, code: Code) -> Result<Option<bool>, Code> {
    value.map(|v| v.as_bool().ok_or(code)).transpose()
}

fn embed(value: Option<&Value>) -> Result<Embed, Code> {
    let e = Object::new(value.ok_or("invalid_embed")?, "invalid_embed")?;
    let text = |key: &str, max: usize, code: Code| {
        e.get(key)
            .map(|v| non_empty(Some(v), max, code))
            .transpose()
    };
    let link = |key: &str, code: Code| e.get(key).map(|v| https_url(Some(v), code)).transpose();

    // Fields are evaluated in order, so the first invalid one decides the error.
    let embed = Embed {
        title: text("title", MAX_EMBED_TITLE_LENGTH, "invalid_embed_title")?,
        description: text(
            "description",
            MAX_EMBED_DESCRIPTION_LENGTH,
            "invalid_embed_description",
        )?,
        url: link("url", "invalid_embed_url")?,
        color: e
            .get("color")
            .map(|v| color(v, "invalid_embed_color"))
            .transpose()?,
        timestamp: e
            .get("timestamp")
            .map(|v| {
                v.as_str()
                    .filter(|v| is_iso8601(v))
                    .map(str::to_owned)
                    .ok_or("invalid_embed_timestamp")
            })
            .transpose()?,
        author_name: text(
            "authorName",
            MAX_EMBED_AUTHOR_NAME_LENGTH,
            "invalid_embed_author_name",
        )?,
        author_url: link("authorUrl", "invalid_embed_author_url")?,
        author_icon_url: link("authorIconUrl", "invalid_embed_author_icon_url")?,
        thumbnail_url: link("thumbnailUrl", "invalid_embed_thumbnail_url")?,
        image_url: link("imageUrl", "invalid_embed_image_url")?,
        footer_text: text(
            "footerText",
            MAX_EMBED_FOOTER_LENGTH,
            "invalid_embed_footer_text",
        )?,
        footer_icon_url: link("footerIconUrl", "invalid_embed_footer_icon_url")?,
        fields: e.get("fields").map(embed_fields).transpose()?,
    };

    // Author and footer links are dropped without a name or a text, which can leave nothing.
    let sent = Embed {
        author_url: embed.author_name.as_ref().and(embed.author_url.clone()),
        author_icon_url: embed
            .author_name
            .as_ref()
            .and(embed.author_icon_url.clone()),
        footer_icon_url: embed
            .footer_text
            .as_ref()
            .and(embed.footer_icon_url.clone()),
        fields: embed.fields.clone().filter(|fields| !fields.is_empty()),
        ..embed.clone()
    };
    if sent == Embed::default() {
        return Err("invalid_embed");
    }
    if embed_length(&embed) > MAX_EMBED_TOTAL_LENGTH {
        return Err("embed_too_long");
    }
    Ok(embed)
}

/// What Discord counts against the total of an embed, in characters without outer whitespace.
fn embed_length(embed: &Embed) -> usize {
    let fields = embed.fields.iter().flatten();
    [
        &embed.title,
        &embed.description,
        &embed.footer_text,
        &embed.author_name,
    ]
    .into_iter()
    .flatten()
    .chain(fields.flat_map(|field| [&field.name, &field.value]))
    .map(|text| text.trim().chars().count())
    .sum()
}

fn embed_fields(value: &Value) -> Result<Vec<EmbedField>, Code> {
    let fields = value
        .as_array()
        .filter(|fields| fields.len() <= MAX_EMBED_FIELDS)
        .ok_or("invalid_embed_fields")?;
    fields
        .iter()
        .map(|field| {
            let f = Object::new(field, "invalid_embed_field")?;
            Ok(EmbedField {
                name: non_empty(
                    f.get("name"),
                    MAX_EMBED_FIELD_NAME_LENGTH,
                    "invalid_embed_field_name",
                )?,
                value: non_empty(
                    f.get("value"),
                    MAX_EMBED_FIELD_VALUE_LENGTH,
                    "invalid_embed_field_value",
                )?,
                inline: boolean(f.get("inline"), "invalid_embed_field_inline")?,
            })
        })
        .collect()
}

/// Validates the body of a request authenticated as `service`.
pub(crate) fn notify_body(raw: &Value, service: &str) -> Result<DirectMessage, Code> {
    let body = Object::new(raw, "invalid_body")?;

    let recipient = snowflake(body.get("discordId"), "invalid_discord_id")?;
    if body.get("service").and_then(Value::as_str) != Some(service) {
        return Err("service_mismatch");
    }

    let kind = match body.get("type") {
        None | Some(Value::Null) => Some("message"),
        Some(value) => value.as_str(),
    };
    let optional_button = || body.get("button").map(blocks::link_button).transpose();

    let content = match kind {
        Some("message") => {
            let text = body
                .get("message")
                .and_then(Value::as_str)
                .filter(|text| !is_blank(text))
                .ok_or("invalid_message")?;
            if length(text) > MAX_MESSAGE_LENGTH {
                return Err("message_too_long");
            }
            let images = match body.get("images") {
                None => Vec::new(),
                images => https_urls(images, 0, MAX_IMAGES, "invalid_images")?,
            };
            Content::Text {
                text: text.to_owned(),
                images,
                button: optional_button()?,
            }
        }
        Some("embed") => Content::Embed {
            embed: Box::new(embed(body.get("embed"))?),
            button: optional_button()?,
        },
        Some("container") => blocks::container_message(body.get("container"))?,
        Some("components") => blocks::components_message(body.get("blocks"))?,
        _ => return Err("invalid_type"),
    };

    Ok(DirectMessage { recipient, content })
}
