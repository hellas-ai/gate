//! Funded Gate acceptance using the SDK's six independently executing validators.
//! The SDK fixture orders blocks; kernel execution, signatures and transports are real.
use super::*;
use hellas_chain::{
    LightClient as _,
    test_support::devnet::{Devnet, DevnetConfig, GenesisOwner, OwnerKind, run},
};
use hellas_gateway::WorkExecutionBackend as _;
use hellas_sdk::kernel::{
    BlockHeight, CoinDelegation, CoinId, DepositScope, Key, PayoutDestination, Side,
};
use std::time::Duration;

fn policy(devnet: &Devnet) -> PaidPolicyInput {
    PaidPolicyInput {
        chain: chain_input(&devnet.profile(0)),
        resource: "page".into(),
        compute_credit_limit: 40,
        delivery_credit_limit: 40,
        fixed_price: 10,
        admission_blocks: 16,
        dispatch_blocks: 16,
        delivery_blocks: 16,
        response_blocks: Some(1024),
        evidence_blocks: None,
        filing_blocks: Some(16),
        min_response_wait_ms: 7500,
        grace_blocks: 16,
        jobs_per_channel: 10,
        client_deposit: 1,
        client_understatement_penalty: 0,
        client_missed_turn_penalty: 0,
        provider_deposit: 101,
        provider_understatement_penalty: 0,
        provider_violation_penalty: 10,
        provider_missed_turn_penalty: 0,
        max_open_offers: 2,
        channel_lifetime_blocks: 10000,
        redelegate_payout: true,
    }
}
async fn sealing_while<T>(devnet: &mut Devnet, work: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(120), async {
        tokio::pin!(work);
        loop {
            tokio::select! {
                result = &mut work => return result,
                _ = tokio::time::sleep(Duration::from_millis(100)) => {},
            }
            devnet.seal().await;
        }
    })
    .await
    .expect("one SDK setup or owner operation completes between fully applied blocks")
}

async fn delegate(
    local: &crate::control::LocalNode,
    policy: &PaidPolicyInput,
    native: Option<&hellas_sdk::kernel::Secp256k1Signer>,
) -> CoinId {
    use hellas_authority::authenticator::kernel_auth;
    use hellas_sdk::coin_owner::OwnerReshape;
    let config = crate::paid::config(&policy.chain, &local.directory).unwrap();
    let client = hellas_chain::client::RemoteLightClient::connect(
        config.chain.validators()[0].clone(),
        Arc::new(hellas_chain::proof_verify::ProofVerifier::for_profile(&config.chain).unwrap()),
    )
    .await
    .unwrap();
    let owner = native.map_or_else(
        || Key::from_bytes(*local.identity.public.owner.as_bytes()),
        |key| key.party_key(),
    );
    let listing = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            match client.get_holdings(owner.into(), None).await {
                Ok(Some(listing)) => break listing,
                Err(hellas_chain::QueryError::StateUnavailable(_)) | Ok(None) => {
                    tokio::time::sleep(Duration::from_millis(50)).await
                }
                other => panic!("coin snapshot: {other:?}"),
            }
        }
    })
    .await
    .unwrap();
    let coin = listing.owned_coins(owner.into())[0].0;
    let plan = OwnerReshape::prepare(
        &client,
        config.network(),
        owner,
        &[coin],
        CoinDelegation::Scoped(
            hellas_sdk::kernel::Secp256k1Signer::from_secret_scalar(
                local.identity.node.node_secret_bytes(),
            )
            .unwrap()
            .party_key(),
            DepositScope {
                max_deposit: policy.provider_deposit,
                max_award: policy.provider_deposit,
                remainder: PayoutDestination::commitment(None),
                max_job_price: policy.fixed_price,
                expiry: BlockHeight::new(2 * policy.channel_lifetime_blocks),
            },
        ),
        Some(policy.provider_deposit),
    )
    .await
    .unwrap();
    let output = plan.output_ids().iter().next().copied().unwrap();
    let auth = if let Some(native) = native {
        hellas_sdk::kernel::Auth::native(native.sign(plan.payload_hash()))
    } else {
        let assertion = local
            .identity
            .passkey
            .assert(hellas_auth::Digest::from(plan.payload_hash().to_bytes()))
            .await
            .unwrap();
        kernel_auth(&local.identity.passkey.public_key().unwrap(), &assertion).unwrap()
    };
    client
        .submit_tx(hellas_chain::domain::Transaction::Kernel(
            plan.authorize(auth).unwrap(),
        ))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            match client.get_holdings(owner.into(), None).await {
                Ok(Some(listing))
                    if listing
                        .owned_coins(owner.into())
                        .iter()
                        .any(|(id, _)| *id == output) =>
                {
                    break;
                }
                Ok(_) | Err(hellas_chain::QueryError::StateUnavailable(_)) => {
                    tokio::time::sleep(Duration::from_millis(100)).await
                }
                Err(error) => panic!("delegation confirmation: {error:?}"),
            }
        }
    })
    .await
    .unwrap();
    output
}

static CHAIN_TEST: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

struct FundedGateway {
    directories: [tempfile::TempDir; 4],
    devnet: Devnet,
    alice: AppState,
    bob: AppState,
    bl: Arc<crate::control::LocalNode>,
    upstream: Upstream,
    request: RunRequest,
}

fn funded_gateway(
    runtime: commonware_runtime::tokio::Context,
) -> impl std::future::Future<Output = ()> {
    Box::pin(async move {
        let _network_slot = CHAIN_TEST.lock().await;
        let _ = tracing_subscriber::fmt()
            .with_env_filter(
                "hellas_sdk=info,hellas_gateway=debug,hellas_work=info,hellas_chain=warn",
            )
            .with_ansi(false)
            .try_init();
        // Keep the large setup and listener futures off the test thread's stack.
        let case = Box::pin(funded_setup(runtime)).await;
        Box::pin(funded_listener(case)).await;
    })
}

async fn funded_setup(runtime: commonware_runtime::tokio::Context) -> FundedGateway {
    const ALICE: GenesisOwner = GenesisOwner {
        kind: OwnerKind::Passkey,
        secret_scalar: [11; 32],
        balance: 200,
    };
    const BOB: GenesisOwner = GenesisOwner {
        kind: OwnerKind::Passkey,
        secret_scalar: [13; 32],
        balance: 10000,
    };
    const NATIVE: GenesisOwner = GenesisOwner {
        kind: OwnerKind::Native,
        secret_scalar: [83; 32],
        balance: 101,
    };
    let mut devnet = Devnet::start(
        runtime,
        DevnetConfig {
            name: "gate_paid",
            owners: vec![ALICE, BOB, NATIVE],
            full_nodes: 2,
        },
    )
    .await;
    devnet.seal().await;
    devnet.keep_certifying();
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let sa = tempfile::tempdir().unwrap();
    let sb = tempfile::tempdir().unwrap();
    let av = Vault::fixture(sa.path());
    let bv = Vault::fixture(sb.path());
    crate::identity::Identity::fixture(
        a.path(),
        &av,
        "Alice".into(),
        ALICE.scalar(),
        crate::test_support::now(),
    )
    .await
    .unwrap();
    crate::identity::Identity::fixture(
        b.path(),
        &bv,
        "Bob".into(),
        BOB.scalar(),
        crate::test_support::now(),
    )
    .await
    .unwrap();
    let alice = AppState::with_vault(a.path(), av).await.unwrap();
    let bob = AppState::with_vault(b.path(), bv).await.unwrap();
    let ast = alice.status().await.unwrap();
    let bst = bob.status().await.unwrap();
    let al = alice.local().await.unwrap();
    let bl = bob.local().await.unwrap();
    assert_eq!(
        ast.identity.principal,
        format!("p256:{}", hex::encode(ALICE.key().to_bytes()))
    );
    assert_eq!(
        bst.identity.principal,
        format!("p256:{}", hex::encode(BOB.key().to_bytes()))
    );
    let native = hellas_sdk::kernel::Secp256k1Signer::from_secret_scalar(NATIVE.scalar()).unwrap();
    let policy = policy(&devnet);
    let upstream = Upstream::start().await;
    let (mut request, _) = grant_https(&alice, &bob, &upstream, "paid", 232).await;
    let revision = alice.provider_view().await.unwrap().revision;
    let view = alice
        .configure_provider(
            revision,
            ProviderChange::OpenAi {
                service: "account".into(),
                method: "responses".into(),
                secret: Some("unused-fixture-key".into()),
            },
        )
        .await
        .unwrap();
    alice
        .configure_resource(
            view.revision,
            ResourceInput {
                name: "shared-model".into(),
                service: "account".into(),
                method: "responses".into(),
                resource: ResourceKind::OpenAi {
                    model: "fixture-model".into(),
                    max_output_tokens: 128,
                    limits: Default::default(),
                    allow_fee_bearing_tools: false,
                },
            },
        )
        .await
        .unwrap();
    // A signed OpenAI Responses HTTP resource can be validated for paid serving on its exact terms,
    // while paid_serve stays unbound until explicitly configured below.
    let mut shared = policy.clone();
    shared.resource = "shared-model".into();
    let _ = crate::paid::validate_serve(
        &PaidServeInput { policy: shared },
        &al.session(false)
            .await
            .unwrap()
            .view()
            .await
            .unwrap()
            .document,
    )
    .unwrap();
    assert!(al.coordinator.paid_policy().await.unwrap().is_none());
    let deposit_coin = sealing_while(&mut devnet, Box::pin(delegate(&al, &policy, None))).await;
    let native_coin =
        sealing_while(&mut devnet, Box::pin(delegate(&al, &policy, Some(&native)))).await;
    eprintln!(
        "real-chain fixture: native and passkey owner delegations finalized through the same SDK"
    );
    alice
        .configure_paid_serve(
            alice.provider_view().await.unwrap().revision,
            PaidServeInput {
                policy: policy.clone(),
            },
        )
        .await
        .unwrap();
    let approved = al.coordinator.paid_policy().await.unwrap().unwrap();
    assert_eq!(
        approved.policy,
        crate::paid::standing_policy(&policy, &al.core().watch().0.document).unwrap()
    );
    let provider = alice.status().await.unwrap();
    let addresses = provider
        .bound_addresses
        .iter()
        .filter_map(|s| s.parse::<std::net::SocketAddr>().ok())
        .filter(|a| a.is_ipv4())
        .map(|a| format!("127.0.0.1:{}", a.port()))
        .collect();
    let mut pool = PaidPoolInput {
        id: "real".into(),
        providers: vec![PaidProviderInput {
            provider: provider.identity.provider_address,
            addresses,
            assurance: RequiredAssurance::ProducerSigned,
            acceptance: Default::default(),
            timeout_seconds: 60,
            policy: client_policy(&policy, FetchPresentation::Http),
        }],
    };
    bob.save_paid_pool(pool.clone()).await.unwrap();
    request.client = WorkTarget::Paid {
        pool_id: "real".into(),
        provider: pool.providers[0].provider.clone(),
        service: pool.providers[0].policy.service.clone(),
        method: pool.providers[0].policy.method.clone(),
    };
    let snapshot = crate::paid::pool_snapshot(b.path(), &pool)
        .unwrap()
        .remove(0);
    let buyer_before = devnet
        .full_node(1)
        .view()
        .unwrap()
        .client()
        .get_holdings(BOB.key(), None)
        .await
        .unwrap()
        .unwrap()
        .owned_coins(BOB.key());
    let refusal = sealing_while(&mut devnet, bl.clients.target(&bl, &request.client))
        .await
        .err()
        .expect("the payer refuses a deposit");
    assert_eq!(
        refusal.to_string(),
        "the offer asks this client for a 1 deposit, more than the 0 it allows (--max-deposit). Nothing was paid."
    );
    pool.providers[0].acceptance.max_deposit = policy.client_deposit;
    pool.providers[0].acceptance.max_funding =
        Some(policy.fixed_price * policy.jobs_per_channel + policy.client_deposit);
    pool.providers[0].acceptance.min_provider_violation_penalty = policy.provider_violation_penalty;
    bob.save_paid_pool(pool.clone()).await.unwrap();
    let target = sealing_while(&mut devnet, bl.clients.target(&bl, &request.client))
        .await
        .unwrap();
    let config = crate::paid::config(&snapshot.input.policy.chain, b.path()).unwrap();
    let discovery = hellas_channel::work_store::discover_setups(
        &config.chain.client_journals(&snapshot.input.provider),
        config.network(),
    )
    .await
    .unwrap();
    assert!(
        discovery.setups.is_empty() && discovery.unidentified.is_empty(),
        "quoting must not create a channel"
    );
    let provider_discovery = hellas_channel::work_store::discover_setups(
        &crate::paid::config(&policy.chain, a.path())
            .unwrap()
            .chain
            .provider_journals(),
        config.network(),
    )
    .await
    .unwrap();
    assert!(provider_discovery.setups.is_empty() && provider_discovery.unidentified.is_empty());
    assert_eq!(
        devnet
            .full_node(1)
            .view()
            .unwrap()
            .client()
            .get_holdings(BOB.key(), None)
            .await
            .unwrap()
            .unwrap()
            .owned_coins(BOB.key()),
        buyer_before,
        "quote discovery must not spend buyer funding"
    );
    let hellas_sdk::BackendState::Paid(paid) = &target.backend.backend(&target.id).unwrap().state
    else {
        panic!("paid target")
    };
    let owner = &paid.owner;
    let owner = owner.clone();
    let signer = hellas_sdk::kernel::Secp256k1Signer::from_secret_scalar(
        bl.identity.node.node_secret_bytes(),
    )
    .unwrap();
    let events = std::sync::Mutex::new(vec![]);
    let id = sealing_while(
        &mut devnet,
        Box::pin(crate::run::execute(&bob, request.clone(), |event| {
            events.lock().unwrap().push(event)
        })),
    )
    .await
    .unwrap();
    let history = bob.history.list(512).unwrap();
    assert_eq!(history.len(), 1, "the funded Run is issued once");
    let record = history.into_iter().find(|entry| entry.id == id).unwrap();
    assert_eq!(record.status, "complete", "{}", record.error);
    assert_eq!(upstream.calls.load(Ordering::SeqCst), 1);
    let events = events.into_inner().unwrap();
    assert!(
        events
            .iter()
            .any(|event| matches!(event, ExecutionEvent::Verification { .. }))
    );
    assert!(
        events
            .iter()
            .any(|event| matches!(event,ExecutionEvent::Finished{run_id} if run_id==&id))
    );
    pool.providers[0].timeout_seconds = 90;
    pool.providers[0].acceptance.max_funding = Some(0);
    bob.save_paid_pool(pool.clone()).await.unwrap();
    let replacement = sealing_while(&mut devnet, bl.clients.target(&bl, &request.client))
        .await
        .unwrap();
    assert!(
        target
            .backend
            .fetch(
                &target.id,
                Arc::new(hellas_gateway::jobs::Jobs::new(
                    Default::default(),
                    crate::test_support::context(),
                ))
                .admit(&hellas_gateway::jobs::Request {
                    origin: hellas_gateway::jobs::Origin::Local,
                    method: "POST".into(),
                    path: "/run".into(),
                })
                .unwrap(),
                hellas_gateway::WorkFetchRequest {
                    service: target.service.clone(),
                    method: target.method.clone(),
                    body: request.input.as_bytes().to_vec()
                }
            )
            .is_err(),
        "Configure must retire the previous target"
    );
    let hellas_sdk::BackendState::Paid(paid) =
        &replacement.backend.backend(&replacement.id).unwrap().state
    else {
        panic!("paid target")
    };
    assert_eq!(paid.options.timeout, Some(Duration::from_secs(90)));
    let args = paid.options.clone();
    bl.session(true)
        .await
        .unwrap()
        .edit(None, |document| {
            document
                .remove_backend(&replacement.id)
                .map_err(anyhow::Error::from_boxed)
        })
        .await
        .unwrap();
    drop(replacement);
    drop(target);
    // Bob's daemon keeps its funded channel's journal open for as long as it
    // runs, so an independent session reopens the channel only once it stops.
    drop(bl);
    assert!(bob.shutdown().await.unwrap());
    drop(bob);
    let endpoint =
        hellas_sdk::iroh::Endpoint::builder(hellas_sdk::iroh::endpoint::presets::Minimal)
            .bind()
            .await
            .unwrap();
    let mut session = sealing_while(
        &mut devnet,
        Box::pin(hellas_sdk::paid_client::PaidWorkSession::open(
            args.clone(),
            endpoint.clone(),
            signer.clone(),
            owner.clone(),
            hellas_sdk::paid_client::SessionOpenMode::Retained,
            Default::default(),
        )),
    )
    .await
    .unwrap();
    let descriptor = session.descriptor();
    let edge = descriptor.channel().edge();
    let terms = descriptor.channel().payment_terms();
    let provider = hellas_sdk::kernel::Secp256k1Signer::from_secret_scalar(
        al.identity.node.node_secret_bytes(),
    )
    .unwrap()
    .party_key();
    assert_eq!(terms.parties.get(Side::B).owner(), ALICE.key().into());
    assert_eq!(terms.parties.get(Side::B).signer(), provider);
    assert_eq!(
        terms.parties.get(Side::B).payout_delegation().key(),
        Some(provider)
    );
    assert_eq!(terms.parties.get(Side::A).owner(), BOB.key().into());
    assert_eq!(descriptor.fixed_price(), policy.fixed_price);
    assert_eq!(
        terms.side[Side::A.index()].cap,
        policy.fixed_price * policy.jobs_per_channel
    );
    assert_eq!(terms.side[Side::B.index()].deposit, policy.provider_deposit);
    assert_eq!(terms.side[Side::A.index()].deposit, policy.client_deposit);
    let completed_terminal = session
        .with_state(|state| {
            assert_eq!(state.jobs().len(), 0);
            assert_eq!(state.terminals().len(), 1);
            assert_eq!(state.proposal_nonce_high_water(Side::A), 1);
            assert_eq!(
                state.ledger(Side::A).credited_cumulative(),
                policy.fixed_price
            );
            let terminal = state.terminals().next().unwrap();
            assert!(matches!(
                terminal.outcome,
                hellas_channel::work_store::TerminalOutcome::Certified { .. }
            ));
            terminal.clone()
        })
        .await
        .unwrap();
    session.shutdown().await;
    drop(session);
    let mut reopened = sealing_while(
        &mut devnet,
        Box::pin(hellas_sdk::paid_client::PaidWorkSession::open(
            args.clone(),
            endpoint.clone(),
            signer,
            owner,
            hellas_sdk::paid_client::SessionOpenMode::Retained,
            Default::default(),
        )),
    )
    .await
    .unwrap();
    assert_eq!(
        reopened.descriptor().channel().edge(),
        edge,
        "retained reopening must not fund a second channel"
    );
    reopened
        .with_state(|state| {
            assert_eq!(state.jobs().len(), 0);
            assert_eq!(state.terminals().len(), 1);
            assert_eq!(state.proposal_nonce_high_water(Side::A), 1);
            assert_eq!(
                state.ledger(Side::A).credited_cumulative(),
                policy.fixed_price
            );
            assert_eq!(state.terminals().next().unwrap(), &completed_terminal);
        })
        .await
        .unwrap();
    reopened.shutdown().await;
    drop(reopened);
    let discovery =
        hellas_channel::work_store::discover_setups(&args.journal_root(), args.config.network())
            .await
            .unwrap();
    assert_eq!(discovery.setups.len(), 1);
    assert!(discovery.unidentified.is_empty());
    let snapshot = devnet
        .full_node(1)
        .view()
        .unwrap()
        .client()
        .get_holdings(NATIVE.key(), None)
        .await
        .unwrap()
        .unwrap();
    assert!(
        snapshot
            .owned_coins(NATIVE.key())
            .iter()
            .any(|(id, _)| *id == native_coin),
        "another owner's delegated coin must remain unspent"
    );
    assert!(
        devnet
            .full_node(0)
            .view()
            .unwrap()
            .client()
            .get_holdings(ALICE.key(), None)
            .await
            .unwrap()
            .unwrap()
            .owned_coins(ALICE.key())
            .iter()
            .all(|(id, _)| *id != deposit_coin)
    );
    assert_eq!(
        upstream.calls.load(Ordering::SeqCst),
        1,
        "reopening must not execute the request again"
    );
    eprintln!("real-chain fixture: funded Run and retained payment verified");
    let bob = AppState::with_vault(b.path(), Vault::fixture(sb.path()))
        .await
        .unwrap();
    let bl = bob.local().await.unwrap();
    FundedGateway {
        directories: [a, b, sa, sb],
        devnet,
        alice,
        bob,
        bl,
        upstream,
        request,
    }
}

async fn funded_listener(case: FundedGateway) {
    let FundedGateway {
        directories: [a, b, sa, _sb],
        mut devnet,
        alice,
        bob,
        bl,
        upstream,
        request,
    } = case;
    eprintln!("real-chain fixture: checking paid listener authentication and delivery");
    let (key, bearer) = bob
        .issue_gateway_key(GatewayKeyInput {
            request_id: hex::encode([234; 16]),
            label: "paid HTTP".into(),
            period: crate::period::Period::Week,
        })
        .await
        .unwrap();
    let config = GatewayConfig {
        client: request.client.clone(),
        http_routes: vec![HttpRouteInput {
            path: "/proxy".into(),
            method: "GET".into(),
            url: format!("{}/", upstream.url),
            max_response_bytes: 4096,
            tls_roots: vec![upstream.root.clone()],
        }],
        port: Some(0),
        zdr: true,
    };
    bob.set_gateway(true, Some(config.clone())).await.unwrap();
    let address = bob.gateway_address().await.unwrap();
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let path = "/proxy";
    let url = format!("{address}{path}");
    let calls = upstream.calls.load(Ordering::SeqCst);
    for token in [None, Some("invalid")] {
        let mut req = gateway_request(&http, &url);
        if let Some(token) = token {
            req = req.bearer_auth(token);
        }
        assert_eq!(req.send().await.unwrap().status(), 401);
    }
    assert_eq!(upstream.calls.load(Ordering::SeqCst), calls);
    sealing_while(
        &mut devnet,
        completed_gateway_response(&http, &url, &bearer),
    )
    .await;
    assert_eq!(upstream.calls.load(Ordering::SeqCst), calls + 1);
    let run = bl.clients.target(&bl, &request.client).await.unwrap();
    assert!(
        bl.session(false)
            .await
            .unwrap()
            .view()
            .await
            .unwrap()
            .document
            .routes
            .iter()
            .all(|route| route.backends == [run.id.clone()])
    );
    assert!(finished(
        &execute(&bl.clients, &bl, &request).await.unwrap()
    ));

    assert!(!b.path().join("gateway-archive").exists());
    {
        let saved = serde_json::to_value(bl.core().watch().0.document).unwrap();
        upstream.hold.store(true, Ordering::SeqCst);
        upstream.started.notified().await;
        let held_http = http.clone();
        let held_url = url.clone();
        let held_bearer = bearer.clone();
        let pending = tokio::spawn(async move {
            completed_gateway_response(&held_http, &held_url, &held_bearer).await;
        });
        tokio::time::timeout(Duration::from_secs(120), upstream.started.notified())
            .await
            .unwrap();
        let mut bad_path = config.clone();
        bad_path.http_routes[0].path = "/proxy?invalid".into();
        let mut duplicate = config.clone();
        duplicate.http_routes.push(duplicate.http_routes[0].clone());
        for candidate in [bad_path, duplicate] {
            let mut desired = desired_https(bob.provider_view().await.unwrap());
            desired.gateway = Some(candidate.clone());
            assert!(bob.preview_apply(desired).await.is_err());
            let refusal = tokio::time::timeout(
                Duration::from_secs(5),
                bob.set_gateway(true, Some(candidate)),
            )
            .await
            .expect("route validation must not wait for accepted work to drain")
            .unwrap_err();
            assert!(
                matches!(
                    refusal.downcast_ref::<hellas_gateway::GatewayError>(),
                    Some(hellas_gateway::GatewayError::Config(
                        hellas_gateway::GatewayConfigError::RoutePath
                            | hellas_gateway::GatewayConfigError::DuplicateRoute
                    ))
                ),
                "{refusal:#}"
            );
            assert_eq!(
                serde_json::to_value(bl.core().watch().0.document).unwrap(),
                saved
            );
            assert_eq!(bob.gateway_address().await.unwrap(), address);
            assert_eq!(bob.status().await.unwrap().gateway.state, "running");
            assert!(!pending.is_finished());
        }
        upstream.release.notify_one();
        pending.await.unwrap();
        upstream.hold.store(false, Ordering::SeqCst);
    }
    let mut archived = config;
    archived.zdr = false;
    bob.set_gateway(true, Some(archived)).await.unwrap();
    let url = format!("{}{path}", bob.gateway_address().await.unwrap());
    completed_gateway_response(&http, &url, &bearer).await;
    assert_eq!(upstream.calls.load(Ordering::SeqCst), calls + 4);
    assert!(
        std::fs::read_dir(b.path().join("gateway-archive"))
            .unwrap()
            .any(|e| e.unwrap().path().join("response.bin").exists())
    );
    bob.revoke_gateway_key(&key.id).await.unwrap();
    assert_eq!(
        gateway_request(&http, &url)
            .bearer_auth(&bearer)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    bob.shutdown().await.unwrap();
    assert!(
        gateway_request(&http, &url)
            .bearer_auth(&bearer)
            .send()
            .await
            .is_err()
    );
    alice.shutdown().await.unwrap();
    drop(alice);
    let reopened = AppState::with_vault(a.path(), Vault::fixture(sa.path()))
        .await
        .unwrap();
    assert!(
        reopened
            .local()
            .await
            .unwrap()
            .coordinator
            .paid_policy()
            .await
            .unwrap()
            .is_some()
    );
    reopened.shutdown().await.unwrap();
    devnet.shutdown().await;
}

fn gateway_request(http: &reqwest::Client, url: &str) -> reqwest::RequestBuilder {
    http.get(url)
}
#[test]
fn paid_automatic_offers_and_http_work_use_real_validators_and_owner_funding() {
    run(funded_gateway);
}
async fn completed_gateway_response(http: &reqwest::Client, url: &str, bearer: &str) {
    tokio::time::timeout(Duration::from_secs(120), async {
        let response = gateway_request(http, url)
            .bearer_auth(bearer)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        assert!(response.text().await.unwrap().contains("hello"));
    })
    .await
    .expect("a full verified response, not only HTTP headers");
}
