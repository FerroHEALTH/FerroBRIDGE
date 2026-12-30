#[tokio::test]
async fn a_merge_into_a_refused_registration_waits_where_the_index_offers_no_search()
-> Result<(), Box<dyn Error>> {
    // The merge says in full whom it goes into, and nobody can compare that.
    let Some(mut backlog) = Backlog::open_over(false).await? else {
        return Ok(());
    };
    mount_no_search(&backlog.upstreams.cdr, (404, None), 1).await;
    backlog.send("A28", "old", None).await?;
    backlog.send_refused("new").await?;
    backlog.person = BRAM;
    backlog.send("A40", "new", Some("old")).await?;
    backlog.work().await?;
    let sent = backlog.index.sent();
    assert_eq!(vec!["!new", "old"], sent, "it waits for the correction");
    backlog.settle("new", Decision::Discard).await?;
    backlog.work().await?;
    let sent = backlog.index.sent();
    assert_eq!(vec!["!new", "old"], sent, "a dismissal lets nothing go");
    let left = vec![waits("old", "merge-behind-discarded")];
    assert_eq!(left, backlog.parked().await?, "a person is asked");
    Ok(())
}
