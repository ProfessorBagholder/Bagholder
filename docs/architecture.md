# Bagholder: the design

This is the design of Bagholder, worked out from what the app is for and where it is going. Every part of the code is judged against it; "the old app did it this way" is never a reason for anything here. `SPEC.md` stays the authority on what each screen shows and how each figure is defined; this document is the authority on how the app is built to deliver that. Where the two disagree, one of them is changed on purpose, and the change says why (§18 lists the changes this design makes to `SPEC.md`).

The previous version of this document was a stage-by-stage plan for porting the Python app to Rust and Svelte. It measured progress by how closely the new build reproduced the old one, and so it carried the old design across with it (that plan is in git at commit 955f7a3). This version replaces it. It was reviewed, before any code was judged against it, by a reviewer who had written none of it; the review's findings are folded in.

## 1. What Bagholder is for

Bagholder is a trader's own record of their money, kept on their own machine, with the market around it and the means to act on it.

- **The record.** Every trade, dividend, interest charge, deposit and corporate event, from every account the person has, kept exactly as the source reported it and never lost.
- **The figures.** What each trade made or lost, what is held and what it is worth, the income it pays, how the whole portfolio has done against the market. Defined exactly in `SPEC.md`. **The figures are the product**: a wrong number is a failed app, however well everything else works.
- **The context.** Prices, charts, news, regulatory filings, short interest, what a fund holds, the market's mood, for what is held and what is watched.
- **The action.** Placing, changing and cancelling real orders, and guarding positions with stop-losses and targets the broker does not offer.
- **The attention.** Telling the person what happened while they were not looking: a fill, a rejection, a filing, a release.

Who uses it: one person, running it themselves, who cares about exactness more than decoration. It runs on whatever machine they have, down to a small single-board computer, and keeps their data to themselves.

What it must never do: show a number it cannot stand behind; lose or silently rewrite what a source reported or what the person wrote; place, change or cancel an order nobody asked for, or believe an order did something the broker did not confirm; hide a failure.

## 2. Where it is going

These are directions the design serves now, not ones bolted on later:

- **More brokerages**, built soon. A person may hold accounts at several at once.
- **Self-hosted, always.** The local, self-hosted app is the product and stays one even if a hosted version appears.
- **Possibly hosted, for many people.** Nothing is built for it ahead of need, but nothing at the centre may assume there is only one person.
- **AI agents** working for the person (§14), scripts, the command line.
- **More data and events**: company fundamentals; corporate events booked from the official record (stage 3b); more regulators and news sources.

## 3. What that demands

1. **Exactness.** Figures are exact to the definition, traceable to the records they came from, never filled in with a guess, and they do not change after the fact without saying so. What is not known is shown as not known, and the person can supply it.
2. **Many unreliable sources.** Brokers' private interfaces, free market-data sites, regulators and news feeds change without notice, rate-limit, go down and disagree, and there will be more of them.
3. **Money moves.** Placing orders and guarding positions is safety-critical; the broker, not the app, is the truth about an order; and an automated action must be bounded.
4. **Many readers, one truth.** The page, agents and scripts see the same figures, computed one way, with access limited to what each is allowed to do.
5. **Live and frugal.** What is on screen is current within seconds of the world changing, and the app does only the work a change requires.
6. **Private, durable, self-contained.** One person's data on their machine, never lost to an update; one program that keeps running and updates safely.

## 4. The shape

```
     brokers (Wealthsimple, next ones)     files (CSV)     the person (entries, adjustments, journal)
                     │                          │                    │
                     ▼                          ▼                    ▼
        ┌─────────────────────────────────── THE BOOK ───────────────────────────────────┐
        │ source records as received (provenance, revisions) → Bagholder's transactions  │
        │ instruments, issuers, accounts · facts the figures used (rates, event values)   │
        │ journal · watchlist · orders, brackets and their event logs · settings          │
        └──────────────────────────────────────────────────────────────────────────────┘
                     │                                                  ▲
 market sources      ▼                                                  │ confirmed fills
 (quotes, bars,  ┌────────────┐     ┌──────────────┐              ┌────────────┐
  news, filings, │ THE ENGINE │────►│ CHANGE FEED  │──┐           │ EXECUTION  │◄── the person's orders
  shorts, …) ──► │ (figures)  │     │ (what moved) │  │           │            │──► brokers
      │          └────────────┘     └──────────────┘  ▼           └────────────┘
      └──► MARKET CACHE (all of it can be fetched again)   one typed interface, with access scopes
                                                           page · agents · CLI · notifications
```

- **The book**: what the person's money did, what they wrote, and every fact a figure was computed from. Nothing in it can be fetched again.
- **The market cache**: what the world's sources said that can be asked again. Losing it loses only time.
- **Sources**: one adapter per outside source, turning what it sends into records or market data, and saying when it no longer can.
- **The engine**: computes every figure in `SPEC.md` from the book and the cache. One implementation.
- **Execution**: turns the person's intent into broker orders and guards positions, with the broker as the authority and hard limits on what it may do on its own.
- **The interface**: one typed, live interface every reader uses, and the notifications that reach the person when they are not looking.

## 5. Identity: what things are called

Everything rests on naming things in Bagholder's own terms, not in any source's.

- **Instrument.** Every instrument has a Bagholder id that never changes. What it is called is an attribute with dates: a listing's symbol and venue (a ticker change, a move between venues), an option contract's underlying, expiry, strike, right and multiplier as the contract states them, a coin's asset. Each source's identifiers for it (a broker's security id, ISIN, CUSIP, FIGI, the OCC option symbol, a Yahoo symbol, a TMX form, a SEC CIK, a SEDAR+ profile) are recorded against it as references. Routing a request to the right source form is a lookup in those references, learned and remembered, never code that knows tickers.
- **Listing.** A symbol on a listing venue, named by a `ListingKey` (`SYMBOL@VENUE`: the market identifier code in Canada, where each exchange lists its own issues; `US` for any US exchange, where one symbol names one listing across every exchange under one national plan; `OTC` for the US over-the-counter market, from every ISO 10383 OTC equity code; `CRYPTO`, `INDEX`, `OCC` for a coin, a directory instrument, an option contract). The venue a record names is read by one rule (`listing::venue_of`: its code where the venue table knows it, else its words), and a record that states no venue reads as on the venue last stated before it, never as on none. Everything the market cache keeps of a listing (its chart and bars, the source that answered, its short interest, breakdowns, news and their marks, the failure lines) is found under its key and no other, so two listings that share a ticker never share what is kept for them, and a key cannot be made without a venue: a book instrument whose records name none gets no market data until one does, and a currency never stands in for a venue. A symbol given with no venue (typed, an old link) is resolved to every listing of it, each with its venue, and none is picked for the person.
- **Issuer.** A company or fund, above its listings. Filings, releases, news and corporate events belong to the issuer; a company listed in Canada and the US is one issuer with two listings, each with its own price, position and short interest. Filings are kept once per document and belong to a filer, the issuer as a regulator numbers it (an SEC CIK), or the listing TMX lists a Canadian issuer's SEDAR+ filings under; a listing's filer is settled from the regulator's own key for the listing (the SEC's ticker-and-exchange list; for SEDAR+, the listing's own TMX form, since SEDAR+ walls off automated readers and TMX's list is its documents), never by a ticker alone across venues. Two listings in Canada and the US are one issuer where the listing exchange's interlisted list pairs them: that is the exchange's own statement, kept beside the strong identifiers, and it never merges instruments.
- **Matching across sources.** Two sources' instruments are the same instrument only on a strong identifier (ISIN, CUSIP, FIGI, the OCC symbol, or the same broker's own id). One broker's two ids are one instrument where the broker itself states it: an id it states retired by a corporate action, with no event row saying what it became, and its one live id of the same symbol, venue and currency (the listing trading on under a new id); an event row that gives up the old id's units states its own succession instead. Such a join is read, never merged: each id keeps its own instrument and everything recorded or chosen under it, the book reads them as the one first seen, and the join is decided again from the records after every write, so an event row arriving after the join parts them exactly as if it had come first. Anything weaker stays a separate instrument until the person links them. Nothing is ever merged on a bare symbol.
- **Account.** Belongs to a broker connection; has a type in Bagholder's vocabulary (cash, margin, registered plan and which), a status, and balances per currency (a Wealthsimple account holds CAD and USD at once). The broker's own account id is a reference.
- **Broker connection.** One login at one broker: its session, its accounts, what it can do (§10). A person may have several.
- **Trade.** A round trip's id is assigned by Bagholder when its opening transaction is first seen and stored; it survives re-deriving transactions, linking a booked fill to the broker's row, a back-dated row arriving, and a corporate event. The journal attaches to that id. A note whose trade no longer exists after a correction is shown as orphaned for the person to re-attach, never dropped.
- **Person.** The self-hosted app has one. Everything the person owns lives in their book; a hosted version is many books opened by id, not a rewrite.

*Why:* the old app used Wealthsimple's ids and bare symbols as identities and derived trade ids from dates, quantities and prices. So a share could take a coin's price, a corporate event had nowhere to live, a second broker would touch every file, and a split inferred differently renamed every earlier trade and cut its notes loose.

## 6. The book

**Two stores, split by whether a thing can be fetched again.**
- **The book** holds everything that cannot: source records, transactions, instruments and their references, issuers, accounts, the journal, watchlist, groups and tiles, orders, brackets and their event logs, notification history, settings, and **every fact a figure was computed from**: the FX rate each conversion used, the declared distribution records a rate was taken from, the values and ratios of corporate events. A figure booked once therefore stays what it was, whatever a source later revises or drops.
- **The market cache** holds what can be asked again: quotes, charts and bar archives, news, filings and their read text, short interest, exposures, universes, gauges. Deleting it loses only time.

Both are SQLite in WAL mode, every multi-row change in one transaction. Broker credentials are in neither (§12).

**Source records are kept as received**, with their source, the source's id, when they arrived and their revisions (a broker replacing its own row keeps the history). A row is marked removed only when its source reports the removal, never because it is missing from an incremental pull, and is counted again when its source states it again: what the source states now is what the book holds, whatever an earlier read made of it.

**Transactions are Bagholder's own**, derived from source records by each source's mapping, deterministically, the mapping's version recorded: buy, sell, dividend, interest, fee, deposit, withdrawal, transfer, corporate event, in one vocabulary for every broker. When a mapping improves, transactions are derived again from the kept records. Transactions make the journal: trades, round trips and their results. Every amount a holding or an account shows is the broker's as it states it (§8, Equity), so a mapping moves the journal and never a holding's units, book value or cash (owner, 2026-10-27; `docs/plans/every-amount-as-wealthsimple-states-it.md`).

**Reconciliation is by execution and is explicit.** When an order fills, each execution is booked at once as a provisional record. When the broker's own rows arrive they are linked to it by the broker's order id or the app's own id (many to many: a partly filled order, several rows for one fill), and the provisional record gives way. Fuzzy matching is only for rows with no ids (a CSV), and a match with more than one candidate is never linked automatically.

**Corporate events are records** from the official source where there is one (the issuer's filing, the exchange's notice, the contract's terms), with the values they need and where each came from. An event whose value is not known is booked as unknown, and the figures it touches say so. Nothing is inferred from the person's own fill prices.

**The person can supply what no source has**: an adjustment record (a cost basis for shares transferred in, a spin-off's allocation, a missing split ratio), recorded as "entered by you", and replaceable by a sourced value later.

**Money and quantities are exact.** Amounts and quantities are decimals, never binary floating point; every amount carries its currency and the types do not allow adding two currencies; conversion uses the Bank of Canada's published rate for that currency on the transaction's day (§7). Ratios and returns, which are statistics, are floating point.

**Schema changes never lose data.** Migrations are numbered, run in order, refuse a book written by a newer version, and are tested against stored copies of every past schema. Before a migration the book is snapshotted, and an update that is rolled back restores that snapshot (§16). A migration may delete rows that count in no figure, after that snapshot, by the owner's decision of 2026-10-21 (migration 37: the earlier app's records).

*Why:* the old book was a table of Wealthsimple rows with derivations mixed in; floating-point money was summed with error compensation so five implementations would agree on the last digit; a missing rate was the constant 1.35 and every non-USD currency was treated as CAD; bad rows were dropped or read as zero.

## 7. Time

- Instants are stored and sent in UTC. They become days and times only where a rule names a zone.
- **The person's home zone** is a setting, an input to the engine. "Today", a year's boundary and a month's are the person's, never the server's (a container runs in UTC).
- **The day a broker files a row under** is part of that broker's mapping (Wealthsimple's is Toronto's: it stamps a date-only row at midnight Toronto time, checked on a full history 2026-09-25).
- **Each venue has its session hours and holidays**, used for which quotes can have moved, the bracket engine's session rules and a resting order's renewal.
- **FX is the Bank of Canada's published rate.** The Bank publishes a rate for every business day at 16:30 Eastern, and the app keeps every one of them from the start of the person's history: a trade on a business day uses that day's rate, one on a weekend or holiday the previous business day's (the Canadian convention, the one the Canada Revenue Agency applies). A trade made today before 16:30 uses today's rate once it is published, and until then its CAD figure is marked as waiting for it: that is the only time a rate does not exist yet. Failing to reach the Bank is a failure of that source like any other (§15): shown, retried, never covered by a number of the app's own.
- Display is in the viewer's zone. Zone rules come from the system's database with a built-in copy where there is none, and tests pin the rules (`docs/plans/time-zone-rules.md`).

## 8. The engine

The engine computes every figure in `SPEC.md`: round trips, positions, cash flows, distributions and their rates, **the equity series and returns**, drawdown, aggregates in CAD, the markets views, and per-month figures (the page does no money arithmetic at all).

- **A pure function of the book and the cache.** No network, clock or disk inside it: today's date, the home zone and the zone rules are inputs. The same inputs always give the same figures.
- **Equity is each account's value as its broker states it** (owner, 2026-09-24): Wealthsimple's daily net value and net deposits per account, summed across accounts, returns net of the flows. It is kept per account, so an account with no broker statement can be given a computed value later; that is not built. **Holdings and cash are the broker's too** (owner, 2026-10-27): each account's units, direction, book value and cash, now and on each past day, are its positions read as of that day (`bagholder_engine::stated`), valued at Bagholder's quote, the only figure of Bagholder's own; a past day is read once and kept. The journal links to a holding where it has a round trip open in it and gives it no amount. A card's or line of credit's balance on a past day is the one past figure worked back from today's and the later transactions. Nothing compares Bagholder's figures with the broker's.
- **Recomputes only what a change touches** and reports what moved (§13).
- **Held to `SPEC.md` by cases written from the spec.** Each case gives inputs and the figures the spec requires, worked out from the definitions, never generated from an implementation's output. Their independence comes from the process, since no person reviews them line by line: the expected figures and working of a new case are written by a separate agent given `SPEC.md`, the case format and the inputs, and not the engine's code; the building session implements against them, and a disagreement is settled against `SPEC.md`, a genuine ambiguity going to the owner as one question. There are cases for every definition, including corporate events, unknown rates and values, several currencies, several brokers and adjustments.
- **One implementation**, in Rust, with a typed entry point (records in, figures and changes out) and no dependency on the server.

## 9. Sources

Every outside source is an adapter behind one contract:

- **What it offers**: which kinds of data for which instruments or markets, with what reach and freshness.
- **How it is asked**: its identifiers, resolved through §5's references; its pace, enforced by one limiter per host; its credentials if any.
- **What it answers, checked.** An adapter checks what it reads: the fields it needs are present and of the right type and range; what it does not read is ignored. On top of shape, it checks meaning: the currency matches the listing's, a timestamp is as fresh as the source claims (a quote fifteen minutes old is not a live price), a price is within bounds of the last one. A reply that fails is a failure of that source, never data. A change in the reply's overall shape (a field that disappeared or appeared) is reported separately so it is noticed before it matters. Real recorded replies are kept as the adapter's test fixtures, with a wrong-shaped and a wrong-meaning reply beside them.
- **Its health.** Every request's outcome is recorded per source, and a source that fails, refuses or changes shape is visible where it matters (§15) while the rest carries on.
- **Choice between sources is data**: an ordered chain per kind of instrument, the winner remembered. No ticker is special-cased in code.

**Finding out what no single source says.** Where a figure needs a fact and the usual source does not carry it, the app goes looking in every source that can state it, rather than assuming or giving up. Payout frequency is the model case. A frequency the issuer *states* comes first: the fund's own page, its distribution announcements ("announces monthly distribution"), and its filed documents. A frequency *inferred* from the declared record's ex-dates, or from the payments received, comes after that. A new holding is looked up the moment it appears, so the person never sees a guess. A fund no source answers for yet is a problem the app keeps working on and shows as one; it is never a steady state and never replaced by a default. Which issuer sources state it is established from their real pages before it is built.

A new source is a new adapter and its fixtures; nothing else changes.

## 10. Brokers

A broker is a source with more to it. Each broker adapter provides:

- **Connection.** Signing in from the person's own device (the page, wherever it is open), keeping the session fresh, knowing when it has lapsed. The server never needs a screen of its own.
- **The pull.** Accounts, balances, positions as the broker states them, its net value history, activity, turned into source records and reconciled.
- **Positions as of a day**: each account's units, book value and cash as the broker states them on a day, asked as of today with the balances (Wealthsimple's document for today, `FetchHoldingsExportPositions`), as of yesterday at each pull, and for a past day a page shows, once (`statement_units`, `statement_cash`). Monthly statements are not read: records an earlier build booked from them are withdrawn by the first pull, and their tables are left unread.
- **Capabilities**, declared: order types per instrument, whether it holds stop orders, whether it modifies in place and what, time-in-force rules, how long it keeps a resting order, **whether it rejects a duplicate client order id**, session rules.
- **Execution**: place, modify, cancel, read one order back, list open orders; every request and reply recorded.

Wealthsimple is the first broker adapter; the CSV importer is a broker adapter without execution. A second brokerage is a new adapter; the book, the engine, execution and the page do not change for it. Differences between brokers are capabilities, not conditions scattered through the app.

## 11. Execution

The part that moves money is built the way order systems are built.

- **Orders are state machines** with their states written down (draft, sending, sent-unconfirmed, pending, partly filled, filled, cancelling, cancelled, expired, rejected, failed) and the only allowed moves. A move happens only on the broker's confirmation, or on a definite failure before anything left the app.
- **Brackets are state machines too**: waiting for the entry, armed, stop resting, target reached and swapping, target resting with the stop watched here, renewing, closing, ended, with their allowed moves. The dangerous moments `SPEC.md` describes (the stop-to-target swap, the seconds with no stop at the broker, renewal at ninety days, closing) are states, not code paths.
- **Every order and bracket has an event log**: each request, each reply, each state change, and **who asked**: the person on the page, an agent, or the engine. The state is what the log says; the log is what any question about an order is answered from.
- **The broker is the authority.** An answer the app cannot read leaves the order "sent, not confirmed" with the problem shown, and the next read-back settles it. Before anything is sent again, the order is read back by its own id; a broker that rejects duplicate ids makes that a second guarantee, not the only one.
- **A fill is booked once, however it is read.** Each execution the broker reports is booked in the book as a provisional record (§6), identified by the broker's own execution id or, where the broker gives none, by the order and the quantity newly filled since the last booking; the booking and the order's event are written in one transaction. Reading the same fill again, two read-backs at the same moment, or an order filling in several parts each book exactly what is new.
- **Nothing that follows live orders works from a partial list.** Open orders and live brackets are found by their state, whatever their number and however many orders came before them; no list the engine acts on is cut at a count.
- **Brackets run on the broker's capabilities**, broker-neutral: a stop the broker holds is placed with the broker; one it does not is watched here. The rules in `SPEC.md` §Brackets are invariants of the bracket's states, each with a test.
- **Guards against Bagholder's own automation misbehaving.** The bracket engine's orders per bracket per minute are capped: a bracket that trips the cap is stopped and the person told, because that many orders in a minute can only be a fault. A trigger fires only on the broker's own quote, and a quote that is not current by its own time is a failed read, shown, never acted on. None of this limits what the person, or an agent they have authorised, chooses to do; any limits on size or count are theirs to set, or not.
- **Tested against a fake broker that misbehaves**: a reply lost or unreadable after a send (the order must end up read back, never "failed"), an order filling in several parts (the book must hold exactly the filled quantity), the same fill read twice and two read-backs at once (booked once), a history of thousands of orders with live ones among the oldest (all followed), a duplicate fill, a cancel confirmed after a fill, replies out of order, a session lapsing mid-swap. Every state and every move has a test.
- **Dry mode** stops every write at the one place requests leave the app.
- **The person can see the engine is watching**: each bracket shows whether the app is running and guarding it, and what protects the position when it is not.

## 12. The interface and access

**One typed interface** for every reader: the page, agents through MCP, the command line. Requests and answers are declared types, and the page's types are generated from the server's.

**Access.**
- The server answers its own machine and the local network, never the internet (`http::admit`, the owner's decision of 2026-10-30). A visitor is judged by their address: the peer, or the last address a reverse proxy on the local network names in `X-Forwarded-For`. One not on a private network is refused, and so is one Bagholder can't tell: Docker's gateway passing a visit on without the visitor's address, or a proxy's HTTP/1.0 naming none. A proxy in a container on a Docker network without IPv6 names Docker's gateway as every IPv6 visitor, home and internet alike: such a visitor (this container's gateway, or a 172.16/12 address ending in .1) is answered and said once a run in the log until the person sets `BAGHOLDER_PROXY_SEES_VISITORS=1` after giving Docker IPv6, and refused from then on. The name asked for is held against DNS rebinding. Directly, only `127.0.0.1`, a private address or a name that can't be in public DNS is answered; through a proxy, any name it routes is. An app on its computer is bound to loopback and answers that computer alone, with a proxy there bringing the local network. A name the person lists (`BAGHOLDER_HOSTS`) is for a proxy with a login of its own whose visitors may be anywhere; the app has no sign-in of its own, so that proxy's is the only one. A refusal says in one sentence what it saw and what to change. The page's address from anywhere (`remote`, `http::remote`) is let in by its own gate alone, on Cloudflare Access's signed pass for its application and the person's email, checked against the team's keys (the owner's decision of 2026-10-29). Every request is checked for its Host and Origin, and every write carries a token that proves it came from the app's own page (*not built: the token is the same on every install; an issue holds it*), so another website open in the same browser cannot reach it.
- Remote access (from another device) goes through a secure tunnel or reverse proxy the person already trusts; the app does not manage certificates itself.
- AI agents reach the app through its MCP tools only (§14; built for reading, on the same machine; and for agents elsewhere through one agents-only listener reached by the person's own tunnel, never the page's: `docs/plans/agents-from-anywhere.md`). The page itself is reached from elsewhere only through the person's own proxy, by a name they list (above).
- **Broker credentials** (*not built: today a file in the data folder*) live in the operating system's keychain where there is one, otherwise in a file only the person's account can read, outside the book, so a copied or moved book never carries them.

**Notifications** are events from the book, execution and sources, each identified by what it is (a fill, a filing's content, a release's words), so one event is told once, through the browser: the page's service worker shows it, sent on the page's stream while a tab is open and by Web Push while none is; the server posts nothing to the operating system.

## 13. Data flow: from a change in the world to the screen

One rule, end to end: **work is done because something changed or something is needed, only that work is done, and only what it changed reaches the screen.** Nothing is reloaded, recomputed or redrawn to be safe, nothing is loaded before it is needed, and nothing already loaded is loaded again.

- **Sources are read on demand.** A source is read because something needs it: a screen showing what it feeds; the prices of what is held and followed, while the app runs, page or none, so a tab opened shows them already read, a market not trading asked only at its next open (by its exchange's calendar) or every fifteen minutes while no page is open (`docs/decisions.md`, 2026-11-04); a notification the person turned on, an agent's request, or a moment known in advance (a token's expiry, the Bank of Canada's 16:30 rate, a pull time). While an order is open or a bracket is live, the broker is read on the cadence the order needs, whether or not anyone is looking. A read that finds nothing new changes nothing. Every periodic read that remains is listed with its reason; a test counts them and fails on one not listed.
- **The engine recomputes only what a change touches.** A change to the record is read by what the book's change log names, and matched again only in the families of holdings it reaches (an instrument across accounts with its contracts, the instruments an event or a transfer joins, an account made whole by a row naming no instrument of a record whose legs are not stated) (`docs/plans/stage-3-the-record-by-change.md`). Where a change only adds rows placed after everything a family has matched, the family's match continues from the state it kept, and only the round trips the rows wrote are worked out again, so an added trade costs the same however long the instrument's history is; a round trip added inside a stretch where every holding of the family was flat is placed there without walking the rest (`docs/plans/matching-from-a-flat-point.md`); any other row placed earlier is walked on from the last clean flat point before it, the match there kept as a cut (`docs/plans/continuing-from-a-flat-stretch.md`); an expiry or an event added matches the family whole (`docs/plans/stage-3-a-change-on-a-deep-history.md`). An instrument's names are kept as rows, re-formed only around the sightings a write changed. A price updates only the positions of that instrument and the totals that include them. What moved is found by comparing new figures with the previous ones by entity id and field. A test holds the result equal to a full rebuild for every kind of change.
- **The page follows what is on screen, and has every screen ready.** It subscribes to the data of what it shows: the header, the current tab's cards under the current filters, an open instrument. Every other tab's screen is read once as the book becomes known and kept (below), so no tab ever opens with nothing (`docs/decisions.md`, 2026-09-28); a screen under new parameters shows the last it had until the new one arrives. A tab already visited stays loaded while the app is open, so going back to it is instant. Long lists (trades, news, distribution history, orders) send the rows in view and more as the person scrolls.
- **After that, only changes are sent.** For each subscription the server sends the entities that moved and their changed fields, keyed by id and numbered. A reader that reconnects resumes from its last number, and after a gap it gets the subscription's state again. A filter change is a new subscription whose rows that stay are kept.
- **Only the element showing a change changes.** The page holds each entity as one object and writes changed fields into it. One price moving changes that holding's figures and the totals that include them, and nothing else on screen. Switching tabs does not rebuild the header, opening an instrument does not reload the lists behind it, and new bars are added to the chart already drawn.
- **What was loaded is kept between opens.** The page keeps, in the browser's own database, the last state of each subscription and everything it loaded on demand (an instrument's bars, filings, short interest, document summaries), each with its version, and the page is first drawn once that is read. Every read goes through one read layer (`web/src/lib/reads.svelte.ts`): it gives the last answer held at once and asks the server in the background, a placeholder standing only for a question never answered; a scan fails on a read made anywhere else, and a browser walk over every screen the router and the panels can show fails on a placeholder where a value was held. On opening it draws from that at once and asks only for what changed since; with nothing changed, nothing is sent. An on-demand read carries its version, and the server answers "unchanged" when it is. What cannot change, a closed day's bars or a filed document, is never asked for again. The browser keeps the page's own code until a release changes it. What the browser keeps is stored under the book's id and the interface version, cleared when the book is cleared, and never holds a credential.
- **Opening the page makes the server do nothing new.** While it runs, the server keeps its figures current, so a page opening is answered from them.
- **Held by tests.**
  1. Opening the app a second time with nothing changed: the screen is drawn from what was kept before any reply arrives, and nothing is sent beyond acknowledging the versions.
  2. A request budget for each interaction: opening each tab, opening an instrument, changing a filter, a price tick, a minute idle. The number and size of requests are recorded, and a test fails when one grows.
  3. For every kind of change, and for switching tabs and changing filters, a test watches the page and fails if an element that did not change is touched.
  4. No request asks for data that nothing on screen shows.

## 14. AI agents

*Built: a read-only connection for agents on the same machine (`bagholder mcp`; `docs/plans/agents-read-the-trade-history.md`, `SPEC.md` §Agents; `docs/decisions.md`, 2026-10-18). It is a stdio program that reads the running server's own `GET` routes through a client that can name no other, so its answers are the page's: the trades with their journal, one trade's executions, the holdings, and the filter lists. Every read the page makes is an agent's tool too, the filings among them (`docs/plans/agents-read-what-the-page-shows.md`; the earlier stand-alone `disclosures-mcp` is gone).*

*Built: the same tools for agents elsewhere (`server/src/agents/`; `docs/plans/agents-from-anywhere.md`, `SPEC.md` agents-5). One agents-only listener on loopback, off until the person switches it on, reached through the tunnel the person chooses, which Bagholder starts as its own child and stops with itself. An agent signs in with MCP's own authorization, approved only on the person's own page, or reads with a key made there; a plain read-only API serves the agents that build a connector from one. The rest of this section is the design for what agents are given beyond reading: writes and market data.*

The person's AI assistants (Claude, or any other that speaks the Model Context Protocol) reach Bagholder through its MCP tools, and only through them: they ask about the book, the figures and the market around a holding, and keep the journal and the watchlist.

- **The tools are the interface's own operations (§12), through one adapter.** The MCP server is built into Bagholder and speaks to the running app; its tools are generated from the interface's declared operations, each with a plain description, so a capability the app gains reaches agents by declaring it once, with no agent-specific code. The separate filings MCP server is folded into this one. Broker credentials and sessions are never visible to an agent.
- **Whether an agent trades, and how, is the person's choice** (`docs/decisions.md`). Execution treats an agent's orders exactly as the person's own: the same state machines, the same broker confirmation, the same record of who asked.
- **What comes from outside is marked as such.** News headlines, filing text and anything else a source wrote reaches the agent labelled as outside content, so text planted in a headline cannot pass for an instruction.
- **An agent's request is demand like any other** (§13): it can ask for fresh data, within the same pacing every source keeps.

## 15. Failures are seen

Every failure has an owner and a place it shows:

- a market source failing or changing shape: the log, as it starts and as it ends; the figure keeps its last value where it is shown, and the header says nothing (the owner, 2026-10-28; brief 79 amended);
- Wealthsimple not read at all (signed out, unreachable, the session refused): one plain sentence in the header ("Wealthsimple couldn't be reached."), and "Synced" stays at the last read; a part of a pull or of the balances read failing (one account's history, the holdings, buying power) is asked again at its own next turn and goes to the log, and "Synced" shows that read's last answer; no step name, account id or reason text reaches the page (`server/src/reading.rs`);
- an order or bracket problem: the order, the Orders panel, a notification;
- a figure that is waiting on a fact the app is still finding out (today's rate before the Bank publishes it, a payout frequency, a corporate event's value): the figure says so while the app works on it;
- the app itself (a book it cannot open, a migration that failed): the page says so instead of loading.

Nothing is logged only to a terminal, and nothing is caught and discarded. Each read of Wealthsimple is asked only of the kinds of account it issues it for (`wealthsimple/src/account_types.rs` `reads`): no read finds out what an account is by failing.

## 16. Running it

- **One program.** A single binary serves the page and runs the engine and background work. It never sets itself up to start at login or as a service; whether it runs all the time is the person's choice (the container keeps it running; `docs/decisions.md`, 2026-09-26).
- **Updates are safe.** An update waits until no order or bracket action is in progress, snapshots the book, swaps the binary, and returns to the previous version and snapshot if the new one does not come up. *Not built: signed releases checked against a key built into the binary; today each archive carries a checksum from the same release.* The container never updates itself; it says a new image is available.
- **One data folder** holds the book, the market cache and settings.
- **Resource use is bounded**: work follows §13, and each host is paced.

### The cost budget

A small machine (a Raspberry Pi) must carry the app at the reference size and well beyond it. The `capacity` workflow (`.github/workflows/capacity.yml`) holds the server to this budget on every pull request that changes the Rust code, on an arm64 runner, on a made-up book of the reference size and on one four times it, built through the real Wealthsimple adapter and pull from replies in Wealthsimple's own shapes, with every shape of the feed on (below, "The shapes the feed has") (`bagholder capacity`, `rust/crates/server/src/capacity.rs`; the constants there and this table are held equal by a test). An added trade's request is answered once its figures are recomputed, so its measurement is held to the 100 ms row, which covers the 1 s one.

| Operation | Budget on a Pi | Where it comes from |
| --- | --- | --- |
| Startup to the first figure | 5 s | RAIL: load "in 5 seconds or less on mid-range mobile devices" (web.dev/articles/rail) |
| An added trade, its request answered | 100 ms | RAIL: "complete a transition initiated by user input within 100 ms" |
| An added trade, to its figures on the stream | 1 s | RAIL: past a second the person loses the thread of the task |
| A small import, to its figures on the stream | 1 s | as the added trade |
| `engine_inputs::brokers` | `BALANCES_EVERY` ÷ accounts at four times the reference size | one balances pass touches every account inside its cadence |
| One `price_changed` | `QUOTES_EVERY` ÷ priced holdings at that size | one quote pass prices every holding inside its minute |
| Net worth by day, worked out once (`net_worth_days`) | `QUOTES_EVERY` ÷ priced holdings at that size | it is worked out again with the Portfolio on every change to the figures, so it has a price change's share; reported, as no person waits on it alone |
| One `Feed::step` for one signal | `QUOTES_EVERY` ÷ the signals one quote pass sends at that size | the most signals a pass sends, inside its minute |

- **The growth rule fails a pull request.** For each operation that answers one change (`brokers`, `price_changed`, `Feed::step`, an added trade's write, an import's linking), the work counted at four times the reference size is under twice the work at the reference size: SQLite's virtual-machine steps (its progress handler, on every connection), allocations (a counting allocator), and the bytes SQLite reads from the operating system, which are its page reads past its own cache (Linux's `/proc/self/io`; the runner is Linux). Work proportional to the book grows about four times; work through an index grows by a B-tree's depth. Counts are the same on every machine. A book grows two ways, and an added trade and an import are judged on both: by breadth (every count four times) and by depth (the reference book with one instrument's history as deep as its deepest, `DEEPEST_ROWS` in `capacity.rs`, then four times as deep), so work that grows with one instrument's history is seen as well as work that grows with the book.
- **A change that does more is judged per unit of what it did.** A buy dated inside a holding's history keeps the position open, so it joins every later round trip into one (a round trip runs flat to flat). Its work is one identity write per round trip it joined, and the growth rule judges its steps, allocations and bytes read per round trip changed (`Measured::changed`, read from the settling). Its wall time is never divided: a person waits on the whole change (#527).
- **Wall time** is the median of seven runs on the runner, times `PI_SLOWDOWN` = 2.1: Raspberry Pi's own Geekbench 6 single-core average for the Pi 5 (764) against published runs of the runner's CPU, Azure Cobalt 100 (1,620 and 1,639). It covers the CPU only and was not measured on hardware; a Pi's storage is slower still, which the page-read count covers. Wall time fails the job only for the operations a person waits on (the first four rows); it is reported for the rest.
- **What is over budget today** is listed in `capacity.rs` (`OVER_BUDGET`), each entry an operation, the measure that is over (time, steps, allocations or bytes read) and its issue. An operation listed for one measure is still held to the others. The job fails when a measure off the list misses its budget, and when one on the list meets it, so the list only shrinks. A wall time within `TIME_SPREAD` (10.6%) of its budget, half the range between runs of the same code on the runner (`capacity.rs` names its runs), is at the edge: it passes only listed with its issue, so a run landing either side of the budget says the same; past the band it is over, and under it a listed one is said to be able to come off, without failing the job (time is noisy, and the listing stays in sight beside its open issue).
- The cost line of every pull request that touches the server or what the page reads pastes the job's table (`CLAUDE.md`, Verifying a change).

### The shapes the feed has

A change to how the book is built from the broker names the shapes of the feed it touches, and the made-up Wealthsimple (`rust/crates/wealthsimple/src/generated.rs`, `Shape`) states them: a move listed by its arrival alone, an account under two ids Wealthsimple links, a closed account with history, a row listed in it after its one full read, a conversion whose detail states the side received alone, and the monthly statements, each statement row in a form a recorded statement writes (`wealthsimple/tests/replies/wealthsimple-statements`, held by `wealthsimple/tests/forms.rs`). Four more state fills as recorded books show them (`FILL_FORMS`): a Canadian listing the feed calls `SYM.TO` and the statement `SYM`, a coin's fill and its fee on rows of their own, a coin's limit sell the feed dates the day it was placed, and a fill whose cash and units the statement states on two rows. Three typed ones, never recorded, are kept only to read again the books 2.10.8 and 2.10.9 wrote (`READ_BY_2_10_9`, `wealthsimple/tests/take_back.rs`). One more states calls written and assigned (`ASSIGNED`), its statement months not yet held to close. Each shape has its pull test over the made-up broker (`wealthsimple/tests/pull.rs`), and one book with every shape on is held to agree with what the broker states. A shape the real feed turns out to have that the made-up broker lacks is added to it first, from the recorded reply of its kind, and the change follows (brief 76).

## 17. How the design is held

- **Tests come from `SPEC.md` and from real source replies**, never from what an older build did.
- **The boundaries are enforced by the build**: the engine is a crate that cannot depend on the network, the store or the clock; only adapters depend on a source's reply types; only execution depends on a broker's order interface; money types have no floating-point conversion outside statistics; a periodic wait not listed in §13 fails a test.
- **Every change is placed in this design before it is built**; a change this design does not cover changes this design first.
- **The design and each stage of work are reviewed by someone who did not build the code**, against §1 to §3.

## 18. Changes to `SPEC.md`

These passages of `SPEC.md` describe an old implementation or contradict this design, and change with it. Everything else in `SPEC.md`, including every decision the owner has made about what the app shows and how it trades, stands.

- Payout frequency (§1, §2 Distribution rate): never assumed. The spec's "12 is assumed" goes; the app finds the frequency out (§9, "Finding out what no single source says").
- An unavailable source (§4 Disclosures, "Source off"): the spec shows nothing; §15 names it on the card, as every failure is shown.
- Trade identity (§2 Trade): Bagholder-assigned, surviving corrections (§5); lots matched by instrument, not symbol and currency.
- Splits (§2 Trade) and option multipliers (§4 Orders, the fill booking): from the record and the contract, never inferred or fixed at 100 (§6, `docs/plans/stage-2-engine.md`, "Corporate events").
- Freshness (§2), the store (§6), the update check's mechanics (§2 Versions), the notifier's Mac applet (§2 Notifications), connecting through a Chrome window on the server (§4): implementation, replaced by §6, §10, §12, §13 and §16, and moved out of the spec.
- The page dividing by twelve (the spec's introduction): the engine gives per-month figures.
- Trade marks (§2 Trade): `SPEC.md` defines only `reward`. The engine also records how a round trip came to be (`deposited`, `split`, `continued`, `from-event`, `transferred`, `rolled`, `assignment`, `no-expiry-record`). Each is defined in `SPEC.md` at the switch, or none reaches the page. `basis-unknown` is a gap on the figure, not a mark: at the switch the page reads it from the figure's gaps (`web/src/lib/Trades.svelte` looks for it among the marks today).
