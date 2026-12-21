// Osthelia-Hub — discord/payload
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Maps domain messages to Discord's "create message" JSON. Unset values are omitted, never `null`.

use domain::{
    Accessory, Attachment, Block, Button, CollapsibleItem, Container, Content, Control, Embed,
    Emoji, Image, MenuGroup, MenuItem, ThumbnailSize,
};
use serde_json::{Map, Value, json};

/// Required on any message built from the Components V2 kit.
const IS_COMPONENTS_V2: u32 = 1 << 15;

pub(crate) fn message(content: &Content) -> Value {
    match content {
        Content::Text {
            text,
            images,
            button,
        } => {
            let embeds = (!images.is_empty()).then(|| {
                images
                    .iter()
                    .map(|url| json!({ "image": { "url": url } }))
                    .collect::<Value>()
            });
            object([
                ("content", Some(json!(text))),
                ("embeds", embeds),
                ("components", button.as_ref().map(single_button)),
            ])
        }
        Content::Embed { embed, button } => object([
            ("embeds", Some(json!([embed_object(embed)]))),
            ("components", button.as_ref().map(single_button)),
        ]),
        Content::Container(container) => v2(&[container_object(container)], &files(content)),
        Content::Components(blocks) => v2(
            &blocks.iter().map(block).collect::<Vec<_>>(),
            &files(content),
        ),
    }
}

fn v2(components: &[Value], files: &[&Attachment]) -> Value {
    let attachments = (!files.is_empty()).then(|| {
        files
            .iter()
            .enumerate()
            .map(|(id, file)| json!({ "id": id, "filename": file.name }))
            .collect::<Value>()
    });
    object([
        ("flags", Some(json!(IS_COMPONENTS_V2))),
        ("components", Some(json!(components))),
        ("attachments", attachments),
    ])
}

/// The files to upload, in the order of their ids in `attachments`.
pub(crate) fn files(content: &Content) -> Vec<&Attachment> {
    let mut found = Vec::new();
    match content {
        Content::Container(container) => collect_files(&container.blocks, &mut found),
        Content::Components(blocks) => collect_files(blocks, &mut found),
        Content::Text { .. } | Content::Embed { .. } => {}
    }
    found
}

fn collect_files<'a>(blocks: &'a [Block], found: &mut Vec<&'a Attachment>) {
    for block in blocks {
        match block {
            Block::File(file) => found.push(file),
            Block::Container(container) => collect_files(&container.blocks, found),
            Block::Collapsible(items) => {
                for item in items {
                    collect_files(&item.blocks, found);
                }
            }
            Block::Text(_)
            | Block::Images(_)
            | Block::Separator { .. }
            | Block::Buttons(_)
            | Block::Section { .. } => {}
        }
    }
}

fn object<const N: usize>(entries: [(&str, Option<Value>); N]) -> Value {
    Value::Object(
        entries
            .into_iter()
            .filter_map(|(key, value)| Some((key.to_owned(), value?)))
            .collect::<Map<_, _>>(),
    )
}

fn text(value: &Option<String>) -> Option<Value> {
    value.as_ref().map(|value| json!(value))
}

fn image(url: &Option<String>) -> Option<Value> {
    url.as_ref().map(|url| json!({ "url": url }))
}

fn emoji(emoji: &Emoji) -> Value {
    match emoji {
        Emoji::Unicode(name) => json!({ "name": name }),
        Emoji::Custom { id, name, animated } => object([
            ("id", Some(json!(id))),
            ("name", Some(json!(name))),
            ("animated", animated.map(Value::from)),
        ]),
    }
}

fn link_button(button: &Button) -> Value {
    object([
        ("type", Some(json!(2))),
        ("style", Some(json!(5))),
        ("label", text(&button.label)),
        ("url", Some(json!(button.url))),
        ("emoji", button.emoji.as_ref().map(emoji)),
        ("disabled", button.disabled.map(Value::from)),
    ])
}

fn control(control: &Control) -> Value {
    match control {
        Control::Link(button) => link_button(button),
        Control::Premium { sku_id } => json!({ "type": 2, "style": 6, "sku_id": sku_id }),
        Control::Menu(groups) => {
            let groups: Value = groups.iter().map(menu_group).collect();
            json!({ "type": 25, "groups": groups })
        }
    }
}

fn menu_group(group: &MenuGroup) -> Value {
    let items: Value = group.items.iter().map(menu_item).collect();
    object([("label", text(&group.label)), ("components", Some(items))])
}

fn menu_item(item: &MenuItem) -> Value {
    object([
        ("type", Some(json!(26))),
        ("style", Some(json!(3))),
        ("label", Some(json!(item.label))),
        ("url", Some(json!(item.url))),
        ("description", text(&item.description)),
        ("emoji", item.emoji.as_ref().map(emoji)),
        ("disabled", item.disabled.map(Value::from)),
    ])
}

fn single_button(button: &Button) -> Value {
    json!([{ "type": 1, "components": [link_button(button)] }])
}

fn embed_object(embed: &Embed) -> Value {
    let author = embed.author_name.as_ref().map(|name| {
        object([
            ("name", Some(json!(name))),
            ("url", text(&embed.author_url)),
            ("icon_url", text(&embed.author_icon_url)),
        ])
    });
    let footer = embed.footer_text.as_ref().map(|footer| {
        object([
            ("text", Some(json!(footer))),
            ("icon_url", text(&embed.footer_icon_url)),
        ])
    });
    let fields = embed.fields.as_ref().map(|fields| {
        fields
            .iter()
            .map(|field| {
                object([
                    ("name", Some(json!(field.name))),
                    ("value", Some(json!(field.value))),
                    ("inline", field.inline.map(Value::from)),
                ])
            })
            .collect::<Value>()
    });
    object([
        ("title", text(&embed.title)),
        ("description", text(&embed.description)),
        ("url", text(&embed.url)),
        ("color", embed.color.map(Value::from)),
        ("timestamp", text(&embed.timestamp)),
        ("author", author),
        ("thumbnail", image(&embed.thumbnail_url)),
        ("image", image(&embed.image_url)),
        ("footer", footer),
        ("fields", fields),
    ])
}

fn container_object(container: &Container) -> Value {
    let blocks: Value = container.blocks.iter().map(block).collect();
    object([
        ("type", Some(json!(17))),
        ("accent_color", container.accent_color.map(Value::from)),
        ("spoiler", container.spoiler.map(Value::from)),
        ("components", Some(blocks)),
    ])
}

fn gallery_item(image: &Image) -> Value {
    object([
        ("media", Some(json!({ "url": image.url }))),
        ("description", text(&image.description)),
        ("spoiler", image.spoiler.map(Value::from)),
    ])
}

fn text_display(content: &str) -> Value {
    json!({ "type": 10, "content": content })
}

fn accessory(accessory: &Accessory) -> Value {
    match accessory {
        Accessory::Control(item) => control(item),
        Accessory::Thumbnail { image, size } => {
            let size = size.map(|size| match size {
                ThumbnailSize::LargeResponsive => 0,
                ThumbnailSize::Large => 1,
                ThumbnailSize::MediumResponsive => 2,
                ThumbnailSize::Medium => 3,
                ThumbnailSize::Small => 4,
            });
            object([
                ("type", Some(json!(11))),
                ("media", Some(json!({ "url": image.url }))),
                ("description", text(&image.description)),
                ("spoiler", image.spoiler.map(Value::from)),
                ("size", size.map(Value::from)),
            ])
        }
    }
}

fn collapsible_item(item: &CollapsibleItem) -> Value {
    let blocks: Value = item.blocks.iter().map(block).collect();
    object([
        ("label", Some(json!(item.label))),
        ("description", text(&item.description)),
        ("expanded", item.expanded.map(Value::from)),
        ("components", Some(blocks)),
    ])
}

fn block(block: &Block) -> Value {
    match block {
        Block::Text(content) => text_display(content),
        Block::Images(images) => {
            let items: Value = images.iter().map(gallery_item).collect();
            json!({ "type": 12, "items": items })
        }
        Block::Separator { large, divider } => object([
            ("type", Some(json!(14))),
            ("divider", divider.map(Value::from)),
            (
                "spacing",
                Some(json!(if *large == Some(true) { 2 } else { 1 })),
            ),
        ]),
        Block::Buttons(controls) => {
            let components: Value = controls.iter().map(control).collect();
            json!({ "type": 1, "components": components })
        }
        Block::Section {
            texts,
            accessory: side,
        } => {
            let texts: Value = texts.iter().map(|t| text_display(t)).collect();
            json!({ "type": 9, "components": texts, "accessory": accessory(side) })
        }
        Block::File(file) => object([
            ("type", Some(json!(13))),
            (
                "file",
                Some(json!({ "url": format!("attachment://{}", file.name) })),
            ),
            ("spoiler", file.spoiler.map(Value::from)),
        ]),
        Block::Collapsible(items) => {
            let items: Value = items.iter().map(collapsible_item).collect();
            json!({ "type": 24, "items": items })
        }
        Block::Container(container) => container_object(container),
    }
}
