// Osthelia-Hub — x/examples/fetch
//
// @copyright Copyright (c) 2026 Osthelia — Osthelia-Hub
// @license   https://github.com/Osthelia/Osthelia-Hub/blob/main/LICENSE.md Osthelia Free License v2.0
// @link      https://github.com/Osthelia/Osthelia-Hub

//! Reads the first page of the timeline of one account for real, to check what the provider returns. Billed.
//!
//! `SOCIALDATA_API_KEY=... cargo run -p x --example fetch -- <handle>`

// A command line tool: its output is the point.
#![allow(clippy::print_stdout)]

use std::error::Error;

use domain::Handle;
use x::{SocialData, TweetSource};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    let key = std::env::var("SOCIALDATA_API_KEY")?;
    let handle: Handle = std::env::args()
        .nth(1)
        .ok_or("usage: fetch <handle>")?
        .parse()
        .map_err(|_| "invalid handle")?;
    let client = SocialData::new(&key)?;

    let user_id = client.resolve_user_id(&handle).await?;
    println!("user id: {user_id}");
    let page = client.fetch_page(&handle, &user_id, None).await?;
    for tweet in &page.tweets {
        println!("{tweet:#?}");
    }
    println!(
        "{} tweet(s), more pages: {}",
        page.tweets.len(),
        page.next_cursor.is_some()
    );
    Ok(())
}
