// Osthelia-Hub — domain/lib
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Shared types. No IO and no secrets, so `ingest` can depend on it safely.

mod fault;
mod health;
mod message;
mod tweet;
mod watch;

pub use fault::{Fault, FaultOrigin};
pub use health::{Health, Status};
pub use message::{
    Accessory, Attachment, Block, Button, CollapsibleItem, Container, Content, Control,
    DirectMessage, Embed, EmbedField, Emoji, Image, MenuGroup, MenuItem, ThumbnailSize,
};
pub use tweet::{Handle, InvalidHandle, InvalidTweetId, Media, MediaKind, Tweet, TweetId};
pub use watch::{
    AccountKind, AccountStatus, AccountUpdate, AppGateway, Classification, Delivery, DeliveryQueue,
    FollowedAccount, GatewayError, Outcome, RetrySignal, Signal, SignalPayload, StoreError,
    StoredFault, Subscriber, TweetSnapshot, Verdict, WatchStore, WatchedAccount, app_of, channel,
    kind_of,
};
