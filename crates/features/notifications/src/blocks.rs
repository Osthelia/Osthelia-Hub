// Osthelia-Hub — notifications/blocks
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Validation of the display components. Those that would make Discord call an application back
//! (action buttons, selects, modals) are not accepted.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use domain::{
    Accessory, Attachment, Block, Button, CollapsibleItem, Container, Content, Control, Emoji,
    Image, MenuGroup, MenuItem, ThumbnailSize,
};
use serde_json::Value;

use crate::validate::{Code, Object, boolean, color, https_url, https_urls, non_empty, snowflake};

const MAX_LABEL_LENGTH: usize = 80;
const MAX_URL_LENGTH: usize = 512;
const MAX_EMOJI_NAME_LENGTH: usize = 32;
const MAX_CONTAINER_BLOCKS: usize = 20;
const MAX_TEXT_LENGTH: usize = 4000;
const MAX_GALLERY_IMAGES: usize = 10;
const MAX_ROW_CONTROLS: usize = 5;
const MAX_SECTION_TEXTS: usize = 3;
const MAX_DESCRIPTION_LENGTH: usize = 1024;
const MAX_MENU_GROUPS: usize = 8;
const MAX_MENU_ITEMS: usize = 8;
const MAX_MENU_TEXT_LENGTH: usize = 100;
const MAX_COLLAPSIBLE_ITEMS: usize = 10;
const MAX_COLLAPSIBLE_TEXT_LENGTH: usize = 100;
/// Set by the Hub. The body limit already bounds their total size.
const MAX_FILES: usize = 10;
const MAX_FILE_NAME_LENGTH: usize = 100;
/// Limits of Discord on a whole message.
const MAX_COMPONENTS: usize = 40;

/// Where a block list sits, which decides what it may hold.
#[derive(Clone, Copy, PartialEq)]
enum Parent {
    Message,
    Container,
    CollapsibleItem,
}

fn list(value: Option<&Value>, max: usize, code: Code) -> Result<&Vec<Value>, Code> {
    value
        .and_then(Value::as_array)
        .filter(|items| (1..=max).contains(&items.len()))
        .ok_or(code)
}

fn optional_text(value: Option<&Value>, max: usize, code: Code) -> Result<Option<String>, Code> {
    value.map(|v| non_empty(Some(v), max, code)).transpose()
}

fn link(value: Option<&Value>, code: Code) -> Result<String, Code> {
    https_url(value, code).and_then(|url| {
        (url.chars().count() <= MAX_URL_LENGTH)
            .then_some(url)
            .ok_or(code)
    })
}

/// A string for a Unicode emoji, `{ "id", "name", "animated" }` for a custom one.
fn emoji(value: Option<&Value>, code: Code) -> Result<Option<Emoji>, Code> {
    let Some(value) = value else {
        return Ok(None);
    };
    if let Value::Object(custom) = value {
        return Ok(Some(Emoji::Custom {
            id: snowflake(custom.get("id"), code)?,
            name: non_empty(custom.get("name"), MAX_EMOJI_NAME_LENGTH, code)?,
            animated: boolean(custom.get("animated"), code)?,
        }));
    }
    non_empty(Some(value), MAX_EMOJI_NAME_LENGTH, code).map(|name| Some(Emoji::Unicode(name)))
}

pub(crate) fn link_button(value: &Value) -> Result<Button, Code> {
    let object = Object::new(value, "invalid_button")?;
    let label = object.get("label");
    // The label is only optional next to an emoji.
    let label = if label.is_none() && object.get("emoji").is_some() {
        None
    } else {
        Some(non_empty(label, MAX_LABEL_LENGTH, "invalid_button_label")?)
    };
    Ok(Button {
        label,
        url: link(object.get("url"), "invalid_button_url")?,
        emoji: emoji(object.get("emoji"), "invalid_button_emoji")?,
        disabled: boolean(object.get("disabled"), "invalid_button_disabled")?,
    })
}

fn menu_item(value: &Value) -> Result<MenuItem, Code> {
    let item = Object::new(value, "invalid_menu_item")?;
    Ok(MenuItem {
        label: non_empty(
            item.get("label"),
            MAX_LABEL_LENGTH,
            "invalid_menu_item_label",
        )?,
        url: link(item.get("url"), "invalid_menu_item_url")?,
        description: optional_text(
            item.get("description"),
            MAX_MENU_TEXT_LENGTH,
            "invalid_menu_item_description",
        )?,
        emoji: emoji(item.get("emoji"), "invalid_menu_item_emoji")?,
        disabled: boolean(item.get("disabled"), "invalid_menu_item_disabled")?,
    })
}

fn menu(value: Option<&Value>) -> Result<Vec<MenuGroup>, Code> {
    let groups = list(value, MAX_MENU_GROUPS, "invalid_menu")?
        .iter()
        .map(|value| {
            let group = Object::new(value, "invalid_menu_group")?;
            Ok(MenuGroup {
                label: optional_text(
                    group.get("label"),
                    MAX_LABEL_LENGTH,
                    "invalid_menu_group_label",
                )?,
                items: list(group.get("items"), MAX_MENU_ITEMS, "invalid_menu_items")?
                    .iter()
                    .map(menu_item)
                    .collect::<Result<_, _>>()?,
            })
        })
        .collect::<Result<Vec<_>, Code>>()?;
    // The limit is on the whole menu, not on each group.
    if groups.iter().map(|group| group.items.len()).sum::<usize>() > MAX_MENU_ITEMS {
        return Err("invalid_menu_items");
    }
    Ok(groups)
}

/// `{ "menu": [...] }`, `{ "skuId": "..." }`, or a link button.
fn control(value: &Value) -> Result<Control, Code> {
    let object = Object::new(value, "invalid_button")?;
    if let Some(groups) = object.get("menu") {
        return menu(Some(groups)).map(Control::Menu);
    }
    if let Some(sku) = object.get("skuId") {
        return snowflake(Some(sku), "invalid_button_sku")
            .map(|sku_id| Control::Premium { sku_id });
    }
    link_button(value).map(Control::Link)
}

fn image(value: &Value, code: Code) -> Result<Image, Code> {
    let object = Object::new(value, code)?;
    Ok(Image {
        url: https_url(object.get("url"), code)?,
        description: optional_text(object.get("description"), MAX_DESCRIPTION_LENGTH, code)?,
        spoiler: boolean(object.get("spoiler"), code)?,
    })
}

/// `urls` for plain images, `items` to describe or hide them.
fn gallery(block: &Object) -> Result<Vec<Image>, Code> {
    const CODE: Code = "invalid_container_images";
    match block.get("items") {
        Some(items) => list(Some(items), MAX_GALLERY_IMAGES, CODE)?
            .iter()
            .map(|item| image(item, CODE))
            .collect(),
        None => Ok(https_urls(block.get("urls"), 1, MAX_GALLERY_IMAGES, CODE)?
            .into_iter()
            .map(|url| Image {
                url,
                description: None,
                spoiler: None,
            })
            .collect()),
    }
}

fn thumbnail_size(value: &Value) -> Result<ThumbnailSize, Code> {
    match value.as_str() {
        Some("large-responsive") => Ok(ThumbnailSize::LargeResponsive),
        Some("large") => Ok(ThumbnailSize::Large),
        Some("medium-responsive") => Ok(ThumbnailSize::MediumResponsive),
        Some("medium") => Ok(ThumbnailSize::Medium),
        Some("small") => Ok(ThumbnailSize::Small),
        _ => Err("invalid_thumbnail_size"),
    }
}

/// `{ "thumbnail": {...} }`, or a control as in a button row.
fn accessory(value: Option<&Value>) -> Result<Accessory, Code> {
    const CODE: Code = "invalid_section_accessory";
    let value = value.ok_or(CODE)?;
    match Object::new(value, CODE)?.get("thumbnail") {
        Some(thumbnail) => {
            let size = Object::new(thumbnail, "invalid_thumbnail")?.get("size");
            Ok(Accessory::Thumbnail {
                image: image(thumbnail, "invalid_thumbnail")?,
                size: size.map(thumbnail_size).transpose()?,
            })
        }
        None => control(value).map(Accessory::Control),
    }
}

/// Also the name Discord refers to the upload by, so it is kept to characters it does not rewrite.
fn file_name(value: Option<&Value>) -> Result<String, Code> {
    value
        .and_then(Value::as_str)
        .filter(|name| {
            (1..=MAX_FILE_NAME_LENGTH).contains(&name.len())
                && !name.starts_with('.')
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        })
        .map(str::to_owned)
        .ok_or("invalid_file_name")
}

fn attachment(block: &Object) -> Result<Attachment, Code> {
    Ok(Attachment {
        name: file_name(block.get("name"))?,
        data: block
            .get("data")
            .and_then(Value::as_str)
            .and_then(|data| STANDARD.decode(data).ok())
            .filter(|data| !data.is_empty())
            .ok_or("invalid_file_data")?,
        spoiler: boolean(block.get("spoiler"), "invalid_file_spoiler")?,
    })
}

fn collapsible_item(value: &Value) -> Result<CollapsibleItem, Code> {
    let item = Object::new(value, "invalid_collapsible_item")?;
    Ok(CollapsibleItem {
        label: non_empty(
            item.get("label"),
            MAX_COLLAPSIBLE_TEXT_LENGTH,
            "invalid_collapsible_label",
        )?,
        description: optional_text(
            item.get("description"),
            MAX_COLLAPSIBLE_TEXT_LENGTH,
            "invalid_collapsible_description",
        )?,
        expanded: boolean(item.get("expanded"), "invalid_collapsible_expanded")?,
        blocks: blocks(
            list(
                item.get("blocks"),
                MAX_COMPONENTS,
                "invalid_collapsible_blocks",
            )?,
            Parent::CollapsibleItem,
        )?,
    })
}

fn block(value: &Value, parent: Parent) -> Result<Block, Code> {
    let b = Object::new(value, "invalid_container_block")?;
    match b.get("kind").and_then(Value::as_str) {
        Some("text") => {
            non_empty(b.get("content"), MAX_TEXT_LENGTH, "invalid_container_text").map(Block::Text)
        }
        Some("images") => gallery(&b).map(Block::Images),
        Some("separator") => Ok(Block::Separator {
            large: boolean(b.get("large"), "invalid_container_separator")?,
            divider: boolean(b.get("divider"), "invalid_container_separator")?,
        }),
        Some("buttons") => list(
            b.get("buttons"),
            MAX_ROW_CONTROLS,
            "invalid_container_buttons",
        )?
        .iter()
        .map(control)
        .collect::<Result<_, _>>()
        .map(Block::Buttons),
        Some("section") => Ok(Block::Section {
            texts: list(b.get("texts"), MAX_SECTION_TEXTS, "invalid_section_texts")?
                .iter()
                .map(|text| non_empty(Some(text), MAX_TEXT_LENGTH, "invalid_section_texts"))
                .collect::<Result<_, _>>()?,
            accessory: accessory(b.get("accessory"))?,
        }),
        Some("file") => attachment(&b).map(Block::File),
        Some("collapsible") if parent != Parent::CollapsibleItem => list(
            b.get("items"),
            MAX_COLLAPSIBLE_ITEMS,
            "invalid_collapsible_items",
        )?
        .iter()
        .map(collapsible_item)
        .collect::<Result<_, _>>()
        .map(Block::Collapsible),
        Some("container") if parent == Parent::Message => {
            container(Some(value)).map(Block::Container)
        }
        _ => Err("invalid_container_block_kind"),
    }
}

fn blocks(values: &[Value], parent: Parent) -> Result<Vec<Block>, Code> {
    values.iter().map(|value| block(value, parent)).collect()
}

fn container(value: Option<&Value>) -> Result<Container, Code> {
    let c = Object::new(value.ok_or("invalid_container")?, "invalid_container")?;
    let accent_color = c
        .get("accentColor")
        .map(|v| color(v, "invalid_container_accent_color"))
        .transpose()?;
    let spoiler = boolean(c.get("spoiler"), "invalid_container_spoiler")?;
    let blocks = blocks(
        list(
            c.get("blocks"),
            MAX_CONTAINER_BLOCKS,
            "invalid_container_blocks",
        )?,
        Parent::Container,
    )?;
    Ok(Container {
        accent_color,
        spoiler,
        blocks,
    })
}

/// What a message uses of the limits that apply to it as a whole.
#[derive(Default)]
struct Usage<'a> {
    components: usize,
    text: usize,
    files: Vec<&'a str>,
}

impl<'a> Usage<'a> {
    fn control(&mut self, control: &Control) {
        self.components += match control {
            Control::Menu(groups) => 1 + groups.iter().map(|g| g.items.len()).sum::<usize>(),
            Control::Link(_) | Control::Premium { .. } => 1,
        };
    }

    fn text(&mut self, text: &str) {
        // Characters, not UTF-16 units: never stricter than Discord.
        self.text += text.chars().count();
    }

    fn add(&mut self, blocks: &'a [Block]) {
        for block in blocks {
            self.components += 1;
            match block {
                Block::Text(text) => self.text(text),
                Block::Images(_) | Block::Separator { .. } => {}
                Block::Buttons(controls) => {
                    for control in controls {
                        self.control(control);
                    }
                }
                Block::Section { texts, accessory } => {
                    for text in texts {
                        self.components += 1;
                        self.text(text);
                    }
                    match accessory {
                        Accessory::Control(control) => self.control(control),
                        Accessory::Thumbnail { .. } => self.components += 1,
                    }
                }
                Block::File(file) => self.files.push(&file.name),
                // The items themselves are not components.
                Block::Collapsible(items) => {
                    for item in items {
                        self.add(&item.blocks);
                    }
                }
                Block::Container(container) => self.add(&container.blocks),
            }
        }
    }

    fn check(mut self) -> Result<(), Code> {
        if self.components > MAX_COMPONENTS {
            return Err("too_many_components");
        }
        if self.text > MAX_TEXT_LENGTH {
            return Err("text_too_long");
        }
        if self.files.len() > MAX_FILES {
            return Err("too_many_files");
        }
        let count = self.files.len();
        self.files.sort_unstable();
        self.files.dedup();
        if self.files.len() != count {
            return Err("duplicate_file_name");
        }
        Ok(())
    }
}

pub(crate) fn container_message(value: Option<&Value>) -> Result<Content, Code> {
    let container = container(value)?;
    let mut usage = Usage {
        // The container itself.
        components: 1,
        ..Usage::default()
    };
    usage.add(&container.blocks);
    usage.check()?;
    Ok(Content::Container(container))
}

pub(crate) fn components_message(value: Option<&Value>) -> Result<Content, Code> {
    let blocks = blocks(
        list(value, MAX_COMPONENTS, "invalid_blocks")?,
        Parent::Message,
    )?;
    let mut usage = Usage::default();
    usage.add(&blocks);
    usage.check()?;
    Ok(Content::Components(blocks))
}
