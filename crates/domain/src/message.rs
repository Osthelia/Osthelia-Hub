// Osthelia-Hub — domain/message
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! A Discord direct message, already validated by whoever built it.

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DirectMessage {
    /// Discord snowflake of the recipient.
    pub recipient: String,
    pub content: Content,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Content {
    Text {
        text: String,
        images: Vec<String>,
        button: Option<Button>,
    },
    Embed {
        embed: Box<Embed>,
        button: Option<Button>,
    },
    Container(Container),
    /// Components sent at the top level of the message.
    Components(Vec<Block>),
}

/// A link button: it opens a URL and Discord sends nothing back.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Button {
    /// Only absent when there is an emoji.
    pub label: Option<String>,
    pub url: String,
    pub emoji: Option<Emoji>,
    pub disabled: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Emoji {
    Unicode(String),
    Custom {
        id: String,
        name: String,
        animated: Option<bool>,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Embed {
    pub title: Option<String>,
    pub description: Option<String>,
    pub url: Option<String>,
    pub color: Option<u32>,
    pub timestamp: Option<String>,
    pub author_name: Option<String>,
    pub author_url: Option<String>,
    pub author_icon_url: Option<String>,
    pub thumbnail_url: Option<String>,
    pub image_url: Option<String>,
    pub footer_text: Option<String>,
    pub footer_icon_url: Option<String>,
    pub fields: Option<Vec<EmbedField>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EmbedField {
    pub name: String,
    pub value: String,
    pub inline: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Container {
    pub accent_color: Option<u32>,
    pub spoiler: Option<bool>,
    pub blocks: Vec<Block>,
}

/// A display component. None of them makes Discord call the application back.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Block {
    Text(String),
    Images(Vec<Image>),
    Separator {
        large: Option<bool>,
        divider: Option<bool>,
    },
    Buttons(Vec<Control>),
    Section {
        texts: Vec<String>,
        accessory: Accessory,
    },
    File(Attachment),
    Collapsible(Vec<CollapsibleItem>),
    /// Only at the top level.
    Container(Container),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Image {
    pub url: String,
    pub description: Option<String>,
    pub spoiler: Option<bool>,
}

/// What an action row holds.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Control {
    Link(Button),
    /// Offers the purchase of an SKU of the application.
    Premium {
        sku_id: String,
    },
    Menu(Vec<MenuGroup>),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Accessory {
    Thumbnail {
        image: Image,
        size: Option<ThumbnailSize>,
    },
    Control(Control),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ThumbnailSize {
    LargeResponsive,
    Large,
    MediumResponsive,
    Medium,
    Small,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MenuGroup {
    pub label: Option<String>,
    pub items: Vec<MenuItem>,
}

/// A link of an overflow menu.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MenuItem {
    pub label: String,
    pub url: String,
    pub description: Option<String>,
    pub emoji: Option<Emoji>,
    pub disabled: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CollapsibleItem {
    pub label: String,
    pub description: Option<String>,
    pub expanded: Option<bool>,
    pub blocks: Vec<Block>,
}

/// A file uploaded with the message.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Attachment {
    pub name: String,
    pub data: Vec<u8>,
    pub spoiler: Option<bool>,
}
