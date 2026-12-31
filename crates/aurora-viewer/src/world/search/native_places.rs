//! Main-grid Places queries use the service's own sort and page order.
use super::{Key, List, Row, RowIcon, Search, Status, Tab, Value, web_places};
use aurora_net::search::{AgentAccess, PLACE_CATEGORY_ANY, Ratings};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{runtime::Handle, sync::oneshot, task::AbortHandle};
use uuid::Uuid;
use web_places::{Client, Kind, Maturity, Page, Request, Sort};

#[derive(Clone)]
struct Query {
    text: String,
    category: &'static str,
    maturity: Maturity,
}

struct Pending {
    query: Query,
    sort: Sort,
    page: usize,
}

type Answer = Result<Page, &'static str>;

struct Flight {
    rx: oneshot::Receiver<Answer>,
    abort: AbortHandle,
}

impl Drop for Flight {
    fn drop(&mut self) {
        self.abort.abort();
    }
}

pub(super) struct State {
    session: Option<Uuid>,
    client: Option<Client>,
    has_cookie: bool,
    query: Option<Query>,
    directory: Option<Result<aurora_net::search::DirQuery, aurora_net::search::QueryError>>,
    sort: Sort,
    next: Option<usize>,
    pending: Option<Pending>,
    flight: Option<Flight>,
    quick: QuickPlaces,
    quick_allowed: bool,
    quick_ask_consent: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            session: None,
            client: None,
            has_cookie: false,
            query: None,
            directory: None,
            sort: Sort::Relevance,
            next: None,
            pending: None,
            flight: None,
            quick: QuickPlaces::default(),
            quick_allowed: false,
            quick_ask_consent: false,
        }
    }
}

impl State {
    pub(super) fn enabled(&self) -> bool {
        self.session.is_some()
    }

    fn clear_quick_places(&mut self) {
        // Dropping the flight aborts it; the cache and results are discarded.
        self.quick = QuickPlaces::default();
        self.quick_allowed = false;
        self.quick_ask_consent = false;
    }

    /// Gate the lifecycle before building any request. Unknown and denied
    /// choices never schedule a query, even if a stale result exists.
    fn prepare_quick_places(&mut self, input: Option<&str>, scope: Option<Maturity>, consent: Option<bool>, now: Instant) -> bool {
        let target = scope.and_then(|m| input.and_then(quick_query).map(|q| (q.to_owned(), m)));
        if consent != Some(true) || scope.is_none() {
            self.clear_quick_places();
            self.quick_ask_consent = consent.is_none() && target.is_some();
            return false;
        }
        self.quick_allowed = true;
        self.quick_ask_consent = false;
        self.quick.retarget(target, now);
        true
    }
}

/// Read-only snapshot for the address field. This state is independent of
/// the Search floater's query, selection, page and sort.
#[derive(Clone, Debug, Default)]
pub struct QuickPlacesView {
    pub enabled: bool,
    pub query: String,
    pub places: Arc<[web_places::Place]>,
    pub phase: QuickPhase,
    pub ask_consent: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum QuickPhase {
    #[default]
    Idle,
    Waiting,
    Ready,
    Failed,
}

impl QuickPlacesView {
    pub fn places_for(&self, text: &str) -> &[web_places::Place] {
        if self.enabled && self.query == text.trim() && self.phase == QuickPhase::Ready {
            &self.places
        } else {
            &[]
        }
    }

    pub fn phase_for(&self, text: &str) -> QuickPhase {
        if !self.enabled || quick_query(text).is_none() {
            QuickPhase::Idle
        } else if self.query != text.trim() {
            QuickPhase::Waiting
        } else {
            self.phase
        }
    }

    /// Local spelling suggestions work with online search disabled, or after
    /// a completed empty or failed query; never upload private local names.
    pub fn local_fallback_for(&self, text: &str) -> bool {
        quick_query(text).is_some()
            && (!self.enabled
                || (matches!(self.phase_for(text), QuickPhase::Ready | QuickPhase::Failed) && self.places_for(text).is_empty()))
    }

    /// Synthetic data only, for the offline UI capture.
    pub fn demo() -> Self {
        let places = (0..QUICK_MAX)
            .map(|i| web_places::Place {
                id: Uuid::from_u128(500 + i as u128),
                index: i + 1,
                kind: Kind::Parcel,
                name: format!("Aurora Demo Place {}", i + 1),
                description: None,
                teleport: format!("secondlife:///app/teleport/Aurora%20Demo/{}/126/33", 130 + i),
                traffic: Some(9000 - i as u64 * 1500),
                maturity: 'g',
            })
            .collect::<Vec<_>>();
        Self {
            enabled: true,
            query: "Aur".into(),
            places: places.into(),
            phase: QuickPhase::Ready,
            ask_consent: false,
        }
    }
}

/// Plain place names only: never send pasted URLs, coordinates, UUIDs or an
/// unreasonably long string to search. Those inputs keep direct navigation.
pub fn quick_query(text: &str) -> Option<&str> {
    let text = text.trim();
    if text.chars().count() < 3
        || text.len() > 160
        || text.contains(['/', '\\', '@', '\r', '\n'])
        || text.contains("://")
        || Uuid::parse_str(text).is_ok()
        || (text.contains(['(', ',']) && crate::slurl::parse(text).is_some_and(|location| location.region != text))
    {
        return None;
    }
    Some(text)
}

const QUICK_DEBOUNCE: Duration = Duration::from_millis(300);
const QUICK_MAX: usize = 3;
const QUICK_CACHE_TTL: Duration = Duration::from_secs(30);
const QUICK_RETRY_DELAY: Duration = Duration::from_secs(1);

/// One page: prefer the server's relevance except for a leading-word match
/// with higher known traffic; then an exact/near name and distinct results.
fn ranked_quick_places(query: &str, mut places: Vec<web_places::Place>) -> Vec<web_places::Place> {
    let normalize = |text: &str| text.split_whitespace().map(str::to_lowercase).collect::<Vec<_>>().join(" ");
    let query = normalize(query);
    let mut ranked = Vec::with_capacity(QUICK_MAX);
    if places.is_empty() {
        return ranked;
    }
    // Preserve server relevance unless a name-leading alternative is also more visited.
    // Leave a distinct exact name for the second slot.
    let mut first_index = 0;
    let first_name = normalize(&places[0].name);
    if !query.is_empty()
        && !first_name.starts_with(&query)
        && let Some(mut best_traffic) = places[0].traffic
    {
        for (i, p) in places.iter().enumerate().skip(1) {
            let name = normalize(&p.name);
            let leading_word = name
                .strip_prefix(&query)
                .is_some_and(|tail| tail.chars().next().is_some_and(|c| !c.is_alphanumeric()));
            if leading_word
                && let Some(traffic) = p.traffic
                && traffic > best_traffic
            {
                first_index = i;
                best_traffic = traffic;
            }
        }
    }
    let first = places.remove(first_index);
    places.retain(|p| p.id != first.id && p.teleport != first.teleport);
    ranked.push(first);
    // Keep an exact name in view without replacing the server's top result.
    let exact = places.iter().position(|p| normalize(&p.name) == query);
    let near = || {
        places
            .iter()
            .position(|p| crate::ui::search_words::every_word_near(&query, &normalize(&p.name), ""))
    };
    if normalize(&ranked[0].name) != query
        && let Some(i) = exact.or_else(near)
    {
        let next = places.remove(i);
        places.retain(|p| p.id != next.id && p.teleport != next.teleport);
        ranked.push(next);
    }
    for place in places {
        if ranked.iter().all(|p| p.id != place.id && p.teleport != place.teleport) {
            ranked.push(place);
            if ranked.len() == QUICK_MAX {
                break;
            }
        }
    }
    ranked
}

struct CachedQuickResult {
    key: (String, Maturity),
    at: Instant,
    places: Arc<[web_places::Place]>,
}

#[derive(Default)]
struct QuickPlaces {
    key: Option<(String, Maturity)>,
    changed: Option<Instant>,
    flight: Option<Flight>,
    places: Arc<[web_places::Place]>,
    phase: QuickPhase,
    // At most one delayed retry for a temporary network failure or empty page.
    retried: bool,
    // One short-lived successful non-empty query, scoped to this editing session.
    cached: Option<CachedQuickResult>,
}

impl QuickPlaces {
    fn retarget(&mut self, next: Option<(String, Maturity)>, now: Instant) {
        if self.key == next {
            return;
        }
        // Dropping Flight aborts any old async task, so stale answers cannot
        // appear under a newly typed query or another maturity scope.
        let cached = self.cached.take().filter(|entry| {
            next.as_ref().is_some_and(|(_, next_scope)| next_scope == &entry.key.1)
                && now.saturating_duration_since(entry.at) < QUICK_CACHE_TTL
        });
        let cached_places = cached
            .as_ref()
            .filter(|entry| next.as_ref() == Some(&entry.key))
            .map(|entry| entry.places.clone());
        *self = Self {
            changed: next.as_ref().map(|_| now),
            phase: if cached_places.is_some() {
                QuickPhase::Ready
            } else if next.is_some() {
                QuickPhase::Waiting
            } else {
                QuickPhase::Idle
            },
            places: cached_places.unwrap_or_default(),
            cached,
            key: next,
            ..Self::default()
        };
    }

    fn due(&self, now: Instant) -> bool {
        self.phase == QuickPhase::Waiting
            && self.flight.is_none()
            && self.changed.is_some_and(|t| {
                let delay = if self.retried { QUICK_RETRY_DELAY } else { QUICK_DEBOUNCE };
                now.saturating_duration_since(t) >= delay
            })
    }

    fn finish(&mut self, answer: Answer, now: Instant) {
        self.flight = None;
        let temporary = match &answer {
            Ok(page) => page.places.is_empty(),
            Err(reason) => matches!(*reason, "Places HTTP request failed" | "Places response interrupted"),
        };
        // Do not retry refusals, maturity/authentication failures or malformed
        // responses. A changed query cancels the retry with the old Flight.
        if temporary && !self.retried && self.key.is_some() {
            self.retried = true;
            self.changed = Some(now);
            self.places = Arc::default();
            self.phase = QuickPhase::Waiting;
            return;
        }
        match answer {
            Ok(page) => {
                let query = self.key.as_ref().map(|(query, _)| query.as_str()).unwrap_or("");
                self.places = ranked_quick_places(query, page.places).into();
                self.phase = QuickPhase::Ready;
                if !self.places.is_empty()
                    && let Some(key) = self.key.clone()
                {
                    self.cached = Some(CachedQuickResult {
                        key,
                        at: now,
                        places: self.places.clone(),
                    });
                }
            }
            Err(_) => {
                self.places = Arc::default();
                self.phase = QuickPhase::Failed;
            }
        }
    }
}
fn category_parameter(category: i8) -> Option<&'static str> {
    Some(match category {
        PLACE_CATEGORY_ANY => "",
        1 => "linden",
        3 => "arts",
        4 => "store",
        5 => "educational",
        6 => "game",
        7 => "gather",
        8 => "newcomer",
        9 => "park",
        10 => "home",
        11 => "shopping",
        13 => "other",
        _ => return None,
    })
}

fn maturity(ratings: Ratings, access: AgentAccess) -> Option<Maturity> {
    match (
        ratings.pg,
        ratings.mature && access.can_access_mature(),
        ratings.adult && access.can_access_adult(),
    ) {
        (true, false, false) => Some(Maturity::General),
        (true, true, false) => Some(Maturity::GeneralModerate),
        (true, true, true) => Some(Maturity::All),
        (false, false, true) => Some(Maturity::Adult),
        _ => None,
    }
}

impl Search {
    pub fn web_places_enabled(&self) -> bool {
        self.web.enabled()
    }

    pub fn web_places_sort(&self) -> Sort {
        self.web.sort
    }

    pub fn web_places_fell_back(&self) -> bool {
        self.list(Tab::Places).is_some_and(|list| list.web_fallback)
    }

    pub fn set_web_places_session(&mut self, session: Option<Uuid>) {
        if self.web.session == session {
            return;
        }
        self.web = State {
            session,
            ..State::default()
        };
        self.lists[Tab::Places.list_index().unwrap()] = List::new(Tab::Places);
        self.out.retain(|command| {
            !matches!(
                command,
                aurora_net::NetCommand::DirQuery {
                    query: aurora_net::search::DirQuery::Places { .. },
                    ..
                }
            )
        });
    }

    pub fn quick_places_view(&self) -> QuickPlacesView {
        QuickPlacesView {
            enabled: self.web.quick_allowed,
            query: self.web.quick.key.as_ref().map(|(q, _)| q.clone()).unwrap_or_default(),
            places: self.web.quick.places.clone(),
            phase: self.web.quick.phase,
            ask_consent: self.web.quick_ask_consent,
        }
    }

    /// Cancel all pending requests and erase online suggestions and cache.
    pub fn clear_quick_places(&mut self) {
        self.web.clear_quick_places();
    }

    /// Aurora's own location-bar integration: a cancellable, debounced Places
    /// request on the existing authenticated search client. Never changes the
    /// separate Search window or its settings.
    pub fn poll_quick_places(
        &mut self,
        runtime: &Handle,
        cookie: Option<&aurora_media::Cookie>,
        input: Option<&str>,
        ratings: Ratings,
        access: AgentAccess,
        consent: Option<bool>,
        now: Instant,
    ) {
        let scope = maturity(ratings, access).filter(|_| self.web.enabled());
        if !self.web.prepare_quick_places(input, scope, consent, now) {
            return;
        }
        if self.web.quick.due(now) {
            if self.web.client.is_none() || (cookie.is_some() && !self.web.has_cookie) {
                match Client::new(super::SearchGrid::Main, self.web.session, cookie) {
                    Ok(client) => {
                        self.web.client = Some(client);
                        self.web.has_cookie = cookie.is_some();
                    }
                    Err(_) => {
                        self.web.quick.finish(Err("client"), now);
                        return;
                    }
                }
            }
            let client = self.web.client.as_ref().unwrap().clone();
            let (query, maturity) = self.web.quick.key.clone().unwrap();
            let (tx, rx) = oneshot::channel();
            let task = runtime.spawn(async move {
                let answer = client
                    .fetch(&Request {
                        query: &query,
                        category: "",
                        maturity,
                        sort: Sort::Relevance,
                        page: 1,
                    })
                    .await;
                let _ = tx.send(answer);
            });
            self.web.quick.flight = Some(Flight {
                rx,
                abort: task.abort_handle(),
            });
        }
        let answer = match self.web.quick.flight.as_mut().map(|f| f.rx.try_recv()) {
            Some(Ok(answer)) => answer,
            Some(Err(oneshot::error::TryRecvError::Closed)) => Err("request cancelled"),
            _ => return,
        };
        self.web.quick.finish(answer, now);
    }
    pub fn sort_web_places(&mut self, sort: Sort) {
        if !self.web.enabled() || self.web_places_fell_back() || self.web.sort == sort {
            return;
        }
        self.web.sort = sort;
        if self.web.query.is_some() {
            self.begin_web_page(1);
        }
    }

    pub fn sort_web_column(&mut self, column: usize) {
        // A list that fell back is a directory list: its headers sort the
        // page in the viewer, as on the grids without the web search.
        if self.web_places_fell_back() {
            if let Some(list) = self.list_mut(Tab::Places) {
                list.sort_by(column);
            }
            return;
        }
        let sort = match (column, self.web.sort) {
            (0, Sort::NameAscending) => Sort::NameDescending,
            (0, _) => Sort::NameAscending,
            (1, _) => Sort::TrafficDescending,
            _ => return,
        };
        self.sort_web_places(sort);
    }

    pub(super) fn find_web_places(&mut self, text: &str, ratings: Ratings, category: i8, access: AgentAccess) {
        self.web.query = None;
        self.web.directory = None;
        self.web.pending = None;
        self.web.flight = None;
        self.web.next = None;
        let list = &mut self.lists[Tab::Places.list_index().unwrap()];
        *list = List::new(Tab::Places);
        list.text = text.trim().to_owned();
        list.web_page = Some(1);
        if list.text.is_empty() {
            list.status = Status::NoQuery;
            return;
        }
        if !ratings.any() {
            list.status = Status::NoContent;
            return;
        }
        self.web.directory = Some(aurora_net::search::places_query(text, ratings, category, access));
        let Some(maturity) = maturity(ratings, access) else {
            self.fallback_web_places();
            return;
        };
        let Some(category) = category_parameter(category) else {
            self.fallback_web_places();
            return;
        };
        self.web.query = Some(Query {
            text: list.text.clone(),
            category,
            maturity,
        });
        self.begin_web_page(1);
    }

    /// Use the original directory request, not a widened web filter. The
    /// directory's pages have a different size, so start at its first page.
    fn fallback_web_places(&mut self) {
        let Some(query) = self.web.directory.take() else {
            return;
        };
        self.web.query = None;
        self.web.pending = None;
        self.web.flight = None;
        self.web.next = None;
        let list = &mut self.lists[Tab::Places.list_index().unwrap()];
        let text = std::mem::take(&mut list.text);
        *list = List::new(Tab::Places);
        list.text = text;
        match query {
            Ok(query) => {
                list.web_fallback = true;
                list.sort = Some((1, true));
                self.out.push(list.begin(query));
            }
            Err(error) => list.refuse(error),
        }
    }

    fn begin_web_page(&mut self, page: usize) {
        let Some(query) = self.web.query.clone() else {
            return;
        };
        self.web.flight = None;
        self.web.next = None;
        self.web.pending = Some(Pending {
            query: query.clone(),
            sort: self.web.sort,
            page,
        });
        let list = &mut self.lists[Tab::Places.list_index().unwrap()];
        *list = List::new(Tab::Places);
        list.text = query.text;
        list.web_page = Some(page);
        list.sort = match self.web.sort {
            Sort::Relevance => None,
            Sort::NameAscending => Some((0, false)),
            Sort::NameDescending => Some((0, true)),
            Sort::TrafficDescending => Some((1, true)),
        };
        list.status = Status::Searching;
    }

    pub(super) fn turn_web_page(&mut self, forward: bool) {
        let list = &self.lists[Tab::Places.list_index().unwrap()];
        if list.status == Status::Searching {
            return;
        }
        let target = if forward {
            self.web.next
        } else {
            list.web_page.filter(|p| *p > 1).map(|p| p - 1)
        };
        if let Some(page) = target {
            self.begin_web_page(page);
        }
    }

    /// Called on the UI thread; HTTP and HTML parsing run on the network runtime.
    pub fn poll_web_places(&mut self, runtime: &Handle, cookie: Option<&aurora_media::Cookie>) {
        if let Some(pending) = self.web.pending.take() {
            if self.web.client.is_none() || (cookie.is_some() && !self.web.has_cookie) {
                match Client::new(super::SearchGrid::Main, self.web.session, cookie) {
                    Ok(client) => {
                        self.web.client = Some(client);
                        self.web.has_cookie = cookie.is_some();
                    }
                    Err(_) => {
                        self.finish_web_page(Err("client"));
                        return;
                    }
                }
            }
            let client = self.web.client.as_ref().unwrap().clone();
            let (tx, rx) = oneshot::channel();
            let task = runtime.spawn(async move {
                let answer = client
                    .fetch(&Request {
                        query: &pending.query.text,
                        category: pending.query.category,
                        maturity: pending.query.maturity,
                        sort: pending.sort,
                        page: pending.page,
                    })
                    .await;
                let _ = tx.send(answer);
            });
            self.web.flight = Some(Flight {
                rx,
                abort: task.abort_handle(),
            });
        }
        let answer = match self.web.flight.as_mut().map(|f| f.rx.try_recv()) {
            Some(Ok(answer)) => answer,
            Some(Err(oneshot::error::TryRecvError::Closed)) => Err("request cancelled"),
            _ => return,
        };
        self.web.flight = None;
        self.finish_web_page(answer);
    }

    fn finish_web_page(&mut self, answer: Answer) {
        let list = &mut self.lists[Tab::Places.list_index().unwrap()];
        let Ok(page) = answer else {
            self.fallback_web_places();
            return;
        };
        let current = list.page();
        if page.next.is_some_and(|next| current.checked_add(1) != Some(next)) {
            self.fallback_web_places();
            return;
        }
        self.web.next = page.next;
        list.has_next = page.next.is_some();
        list.web_total = Some(page.total);
        for place in page.places {
            let key = match place.kind {
                Kind::Parcel => Key::Id(place.id),
                Kind::Region => Key::Region(place.id),
            };
            list.rows.push(Row {
                key,
                name: place.name.clone(),
                icon: RowIcon::Place,
                values: vec![place.traffic.and_then(|n| i64::try_from(n).ok()).map_or(Value::None, Value::Int)],
            });
            list.web_results.insert(key, place);
        }
        list.status = if list.rows.is_empty() {
            Status::NotFound(list.text.clone())
        } else {
            Status::Found
        };
        if let Some(key) = list.rows.first().map(|row| row.key) {
            self.select(Tab::Places, key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use web_places::Place;

    #[test]
    fn quick_places_debounce_retarget_and_keeps_ranked_results() {
        let now = Instant::now();
        let mut quick = QuickPlaces::default();
        assert_eq!(quick_query(" demo "), Some("demo"));
        assert!(quick_query("cu").is_none());
        assert!(quick_query("https://maps.secondlife.com/Example/1/2/3").is_none());
        assert!(quick_query("Example (128, 128, 25)").is_none());
        assert!(quick_query("Example, 128, 128, 25").is_none());
        assert_eq!(quick_query("Store, Gallery"), Some("Store, Gallery"));
        quick.retarget(Some(("demo".into(), Maturity::General)), now);
        assert!(!quick.due(now + Duration::from_millis(299)));
        assert!(quick.due(now + Duration::from_millis(300)));
        let places = (0..5)
            .map(|n| Place {
                id: Uuid::from_u128(n + 1),
                index: n as usize + 1,
                kind: Kind::Parcel,
                name: format!("Place {n}"),
                description: None,
                teleport: format!("secondlife:///app/teleport/Demo/{n}/2/3"),
                traffic: (n != 0).then_some(100 + n as u64),
                maturity: 'g',
            })
            .collect::<Vec<_>>();
        quick.finish(
            Ok(Page {
                total: 5,
                next: None,
                places,
            }),
            now,
        );
        assert_eq!(quick.places.iter().map(|p| p.index).collect::<Vec<_>>(), vec![1, 2, 3]);
        assert_eq!(quick.places[0].traffic, None);
        quick.retarget(Some(("other".into(), Maturity::General)), now);
        assert!(quick.places.is_empty());
        assert_eq!(quick.phase, QuickPhase::Waiting);
        quick.retarget(Some(("demo".into(), Maturity::General)), now);
        assert_eq!(quick.phase, QuickPhase::Ready);
        assert_eq!(quick.places.len(), 3);
        quick.retarget(Some(("demo".into(), Maturity::All)), now);
        assert_eq!(quick.phase, QuickPhase::Waiting);
        assert!(quick.places.is_empty());
        quick.retarget(None, now);
        assert_eq!(quick.phase, QuickPhase::Idle);
    }
    #[test]
    fn quick_places_preserve_relevance_then_exact_and_skip_duplicates() {
        let place = |id, name: &str, destination: &str| Place {
            id: Uuid::from_u128(id),
            index: id as usize,
            kind: Kind::Parcel,
            name: name.into(),
            description: None,
            teleport: destination.into(),
            traffic: None,
            maturity: 'g',
        };
        let ranked = ranked_quick_places(
            "Dem",
            vec![
                place(1, "DemoPlace", "secondlife:///app/teleport/Demo/1/2/3"),
                place(2, "DemoPlace", "secondlife:///app/teleport/Demo/1/2/3"),
                place(3, "Dem World", "secondlife:///app/teleport/Demo/3/2/3"),
                place(4, "DEM", "secondlife:///app/teleport/Demo/4/2/3"),
            ],
        );
        assert_eq!(
            ranked.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            ["DemoPlace", "DEM", "Dem World"]
        );
    }

    #[test]
    fn quick_places_promotes_a_leading_name_with_higher_traffic() {
        let place = |id, name: &str, traffic| Place {
            id: Uuid::from_u128(id),
            index: id as usize,
            kind: Kind::Parcel,
            name: name.into(),
            description: None,
            teleport: format!("secondlife:///app/teleport/Demo/{id}/2/3"),
            traffic: Some(traffic),
            maturity: 'g',
        };
        let ranked = ranked_quick_places(
            "Example",
            vec![
                place(1, "Plaza by Example", 492),
                place(2, "Example - Main Store", 8347),
                place(3, "Example", 200),
                place(4, "Unrelated", 90000),
            ],
        );
        assert_eq!(ranked.iter().map(|p| p.index).collect::<Vec<_>>(), [2, 3, 1]);
    }

    #[test]
    fn quick_places_consent_gates_before_any_request_and_revoke_clears_state() {
        let now = Instant::now();
        let scope = Some(Maturity::General);
        let mut state = State::default();
        for input in [None, Some("A"), Some("Ab"), Some("Demo/128/128/33")] {
            assert!(!state.prepare_quick_places(input, scope, None, now));
            assert!(!state.quick_ask_consent);
            assert!(state.quick.key.is_none());
        }
        assert!(!state.prepare_quick_places(Some("Example"), None, None, now));
        assert!(!state.quick_ask_consent, "no service or maturity scope, no question");
        assert!(!state.prepare_quick_places(Some("Example"), scope, None, now));
        assert!(state.quick_ask_consent);
        assert!(!state.quick_allowed && !state.quick.due(now + QUICK_DEBOUNCE));
        assert!(state.quick.key.is_none());
        assert!(!state.prepare_quick_places(Some("Example"), scope, Some(false), now));
        assert!(!state.quick_ask_consent && state.quick.key.is_none());
        assert!(!state.quick.due(now + QUICK_DEBOUNCE));
        assert!(state.prepare_quick_places(Some("Example"), scope, Some(true), now));
        assert!(state.quick_allowed);
        assert!(!state.quick.due(now));
        assert!(state.quick.due(now + QUICK_DEBOUNCE));
        assert_eq!(state.quick.key.as_ref().map(|(q, _)| q.as_str()), Some("Example"));
        let result = QuickPlacesView::demo().places[0].clone();
        state.quick.finish(
            Ok(Page {
                total: 1,
                next: None,
                places: vec![result],
            }),
            now,
        );
        assert!(!state.quick.places.is_empty() && state.quick.cached.is_some());
        // A pending task is also dropped and aborted by revoking permission.
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let (tx, rx) = oneshot::channel();
        let task = runtime.spawn(async move {
            let _tx = tx;
            std::future::pending::<()>().await;
        });
        state.quick.flight = Some(Flight {
            rx,
            abort: task.abort_handle(),
        });
        assert!(!state.prepare_quick_places(Some("Example"), scope, Some(false), now));
        assert!(!state.quick_allowed && !state.quick_ask_consent);
        assert!(state.quick.key.is_none() && state.quick.places.is_empty() && state.quick.cached.is_none());
        assert!(state.quick.flight.is_none() && !state.quick.due(now + QUICK_DEBOUNCE));
        assert!(runtime.block_on(task).unwrap_err().is_cancelled());
        assert!(state.prepare_quick_places(Some("Example"), scope, Some(true), now));
        assert!(state.quick.places.is_empty(), "re-enabling cannot resurrect a cleared result");
        assert_eq!(state.quick.phase, QuickPhase::Waiting);
    }

    #[test]
    fn quick_places_choice_defaults_to_unknown_and_is_serialized() {
        let mut settings: crate::world::search::SearchSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings.quick_places_consent, None);
        for answer in [Some(false), Some(true)] {
            settings.quick_places_consent = answer;
            let stored = serde_json::to_string(&settings).unwrap();
            let restored: crate::world::search::SearchSettings = serde_json::from_str(&stored).unwrap();
            assert_eq!(restored.quick_places_consent, answer);
        }
        let demo = QuickPlacesView::demo();
        assert!(demo.enabled && !demo.ask_consent);
        assert_eq!(demo.places.len(), 3);
    }

    #[test]
    fn quick_places_empty_response_never_schedules_a_private_name_correction() {
        let now = Instant::now();
        let mut quick = QuickPlaces::default();
        let key = Some(("Examplea".into(), Maturity::General));
        let empty = || {
            Ok(Page {
                total: 0,
                next: None,
                places: Vec::new(),
            })
        };
        quick.retarget(key.clone(), now);
        quick.finish(empty(), now);
        assert!(quick.due(now + QUICK_RETRY_DELAY));
        quick.finish(empty(), now + QUICK_RETRY_DELAY);
        assert_eq!(quick.phase, QuickPhase::Ready);
        assert_eq!(quick.key, key);
        assert!(!quick.due(now + Duration::from_secs(5)));
        let view = QuickPlacesView {
            enabled: true,
            query: "Examplea".into(),
            phase: QuickPhase::Ready,
            ..Default::default()
        };
        assert!(view.local_fallback_for("Examplea"));
        assert!(!view.local_fallback_for("Example/128/128/33"));
    }
    #[test]
    fn quick_places_retries_empty_or_temporary_failure_only_once() {
        let now = Instant::now();
        let mut quick = QuickPlaces::default();
        let key = Some(("Demo Place".into(), Maturity::General));
        let empty = || {
            Ok(Page {
                total: 0,
                next: None,
                places: Vec::new(),
            })
        };
        quick.retarget(key.clone(), now);
        quick.finish(empty(), now);
        assert!(quick.retried && quick.phase == QuickPhase::Waiting);
        assert!(!quick.due(now + Duration::from_millis(999)));
        assert!(quick.due(now + QUICK_RETRY_DELAY));
        quick.finish(empty(), now + QUICK_RETRY_DELAY);
        assert_eq!(quick.phase, QuickPhase::Ready);
        assert!(quick.cached.is_none());
        assert!(!quick.due(now + Duration::from_secs(3)));

        quick.retarget(Some(("Other".into(), Maturity::General)), now);
        quick.finish(Err("Places HTTP request failed"), now);
        assert!(quick.retried && quick.phase == QuickPhase::Waiting);
        quick.finish(Err("Places HTTP request failed"), now + QUICK_RETRY_DELAY);
        assert_eq!(quick.phase, QuickPhase::Failed);
        assert!(quick.cached.is_none());

        quick.retarget(key, now);
        assert!(!quick.retried);
        quick.finish(Err("Places server did not grant requested maturity"), now);
        assert_eq!(quick.phase, QuickPhase::Failed);
        assert!(!quick.retried);
        quick.retarget(None, now);
        assert_eq!(quick.phase, QuickPhase::Idle);
    }

    #[test]
    fn web_places_server_order_and_page_changes() {
        let mut search = Search::default();
        search.set_web_places_session(Some(Uuid::from_u128(1)));
        search.find_web_places("example", Ratings::default(), PLACE_CATEGORY_ANY, AgentAccess::default());
        let place = |id, name: &str, kind| Place {
            id: Uuid::from_u128(id),
            index: id as usize,
            kind,
            name: name.to_owned(),
            description: None,
            teleport: "secondlife:///app/teleport/Example/1/2/3".into(),
            traffic: Some(id as u64),
            maturity: 'g',
        };
        search.web.pending = None;
        search.finish_web_page(Ok(Page {
            total: 21,
            next: Some(2),
            places: vec![place(2, "Z", Kind::Region), place(3, "A", Kind::Parcel)],
        }));
        let list = search.list(Tab::Places).unwrap();
        assert_eq!(list.sorted()[0].name, "Z");
        assert_eq!(list.selected, Some(Key::Region(Uuid::from_u128(2))));
        assert!(search.take_commands().is_empty());
        search.turn_page(Tab::Places, true);
        assert_eq!(search.web.pending.as_ref().unwrap().page, 2);
        search.sort_web_places(Sort::NameAscending);
        let pending = search.web.pending.as_ref().unwrap();
        assert_eq!(pending.page, 1);
        assert_eq!(pending.sort, Sort::NameAscending);
        assert!(search.list(Tab::Places).unwrap().rows.is_empty());
        search.set_web_places_session(None);
        assert!(search.web.pending.is_none());
        assert!(!search.web_places_enabled());
    }

    #[test]
    fn web_places_traffic_header_keeps_descending_order() {
        let mut search = Search::default();
        search.set_web_places_session(Some(Uuid::from_u128(1)));
        search.find_web_places("example", Ratings::default(), PLACE_CATEGORY_ANY, AgentAccess::default());
        assert_eq!(search.web_places_sort(), Sort::Relevance);
        search.sort_web_column(1);
        assert_eq!(search.web.pending.as_ref().unwrap().sort, Sort::TrafficDescending);
        search.sort_web_column(1);
        assert_eq!(search.web_places_sort(), Sort::TrafficDescending);
        search.sort_web_places(Sort::Relevance);
        assert_eq!(search.web.pending.as_ref().unwrap().sort, Sort::Relevance);
    }

    const ACCESS: AgentAccess = AgentAccess { max: 42, preferred: 42 };

    fn find_places(search: &mut Search, ratings: Ratings, category: i8) {
        search.find(
            super::super::Request::Places {
                text: "example store".into(),
                ratings,
                category,
            },
            ACCESS,
            std::time::Instant::now(),
        );
    }

    fn directory_command(search: &mut Search, ratings: Ratings, category: i8, offset: i32) -> Uuid {
        let expected = aurora_net::search::places_query("example store", ratings, category, ACCESS).unwrap();
        let commands = search.take_commands();
        let mut queries = commands.into_iter().filter_map(|command| match command {
            aurora_net::NetCommand::DirQuery { id, start, query } => Some((id, start, query)),
            _ => None,
        });
        let (id, start, query) = queries.next().expect("directory request");
        assert!(queries.next().is_none());
        assert_eq!(start, offset);
        assert_eq!(query, expected);
        let list = search.list(Tab::Places).unwrap();
        assert!(list.web_fallback);
        assert_eq!(list.web_page, None);
        assert_eq!(list.web_total, None);
        assert!(list.web_results.is_empty());
        assert_eq!(list.sort, Some((1, true)));
        assert_eq!(list.status, Status::Searching);
        assert!(search.web.pending.is_none());
        assert!(search.web.flight.is_none());
        assert!(search.web.query.is_none());
        id
    }

    fn directory_reply(search: &mut Search, id: Uuid, count: usize) {
        let rows = (0..count)
            .map(|i| aurora_net::search::PlaceRow {
                parcel: Uuid::from_u128(100 + i as u128),
                name: format!("Example {i}"),
                for_sale: false,
                auction: false,
                dwell: (count - i) as f32,
            })
            .collect();
        search.apply_reply(&aurora_net::search::DirReply {
            query_id: id,
            status: None,
            rows: aurora_net::search::DirRows::Places(rows),
        });
        let list = search.list(Tab::Places).unwrap();
        assert_eq!(list.status, Status::Found);
        assert!(list.web_fallback);
        assert_eq!(list.rows.len(), count.min(aurora_net::search::RESULT_PAGE_SIZE));
        assert_eq!(list.sorted()[0].name, "Example 0");
        assert_eq!(list.selected, Some(Key::Id(Uuid::from_u128(100))));
    }

    #[test]
    fn web_places_fetch_and_parse_failures_use_the_original_directory_query() {
        let ratings = Ratings {
            pg: true,
            mature: true,
            adult: true,
        };
        for answer in [Err("Places HTTP request failed"), web_places::parse("<html>Unexpected page</html>")] {
            assert!(answer.is_err());
            let mut search = Search::default();
            search.set_web_places_session(Some(Uuid::from_u128(1)));
            find_places(&mut search, ratings, 4);
            assert!(search.take_commands().is_empty());
            search.finish_web_page(answer);
            let id = directory_command(&mut search, ratings, 4, 0);
            directory_reply(&mut search, id, 2);
        }
    }

    #[test]
    fn web_places_unsupported_filters_use_the_original_directory_query() {
        let ratings = [
            Ratings {
                pg: false,
                mature: true,
                adult: false,
            },
            Ratings {
                pg: true,
                mature: false,
                adult: true,
            },
            Ratings {
                pg: false,
                mature: true,
                adult: true,
            },
        ];
        let cases = ratings
            .into_iter()
            .map(|r| (r, 4))
            .chain([2, 12, 14].map(|c| (Ratings::default(), c)));
        for (ratings, category) in cases {
            let mut search = Search::default();
            search.set_web_places_session(Some(Uuid::from_u128(1)));
            find_places(&mut search, ratings, category);
            let id = directory_command(&mut search, ratings, category, 0);
            directory_reply(&mut search, id, 2);
        }
    }

    #[test]
    fn web_places_fallback_pages_stay_on_the_directory_until_a_new_search() {
        let mut search = Search::default();
        let ratings = Ratings::default();
        let category = 4;
        let page_size = aurora_net::search::RESULT_PAGE_SIZE;
        search.set_web_places_session(Some(Uuid::from_u128(1)));
        find_places(&mut search, ratings, category);
        search.begin_web_page(3);
        search.finish_web_page(Err("Places HTTP request failed"));
        let id = directory_command(&mut search, ratings, category, 0);
        directory_reply(&mut search, id, page_size + 1);
        assert!(search.list(Tab::Places).unwrap().has_next);
        search.sort_web_places(Sort::NameAscending);
        search.turn_page(Tab::Places, true);
        let id = directory_command(&mut search, ratings, category, page_size as i32);
        directory_reply(&mut search, id, 2);
        assert_eq!(search.list(Tab::Places).unwrap().page(), 2);
        assert!(search.list(Tab::Places).unwrap().has_back());
        search.turn_page(Tab::Places, false);
        let id = directory_command(&mut search, ratings, category, 0);
        directory_reply(&mut search, id, page_size + 1);
        assert_eq!(search.list(Tab::Places).unwrap().page(), 1);
        search.take_commands();
        find_places(&mut search, ratings, category);
        assert!(!search.web_places_fell_back());
        assert!(search.web.pending.is_some());
        assert_eq!(search.web_places_sort(), Sort::Relevance);
        assert!(search.take_commands().is_empty());
        // A late directory reply from the previous search cannot replace the web list.
        search.apply_reply(&aurora_net::search::DirReply {
            query_id: id,
            status: None,
            rows: aurora_net::search::DirRows::Places(Vec::new()),
        });
        assert_eq!(search.list(Tab::Places).unwrap().status, Status::Searching);
    }

    #[test]
    fn web_places_fallback_headers_sort_the_page_like_a_directory_list() {
        let mut search = Search::default();
        let ratings = Ratings {
            pg: false,
            mature: true,
            adult: false,
        };
        search.set_web_places_session(Some(Uuid::from_u128(1)));
        find_places(&mut search, ratings, 4);
        let id = directory_command(&mut search, ratings, 4, 0);
        directory_reply(&mut search, id, 3);
        // the selected row asked for its parcel
        search.take_commands();
        let names = |search: &Search| -> Vec<String> {
            let list = search.list(Tab::Places).unwrap();
            list.sorted().iter().map(|row| row.name.clone()).collect()
        };
        assert_eq!(names(&search), ["Example 0", "Example 1", "Example 2"]);
        // the traffic header reverses the order, the name header sorts by name
        for (column, sort, first) in [
            (1, (1, false), "Example 2"),
            (0, (0, false), "Example 0"),
            (0, (0, true), "Example 2"),
            (1, (1, false), "Example 2"),
            (1, (1, true), "Example 0"),
        ] {
            search.sort_web_column(column);
            assert_eq!(search.list(Tab::Places).unwrap().sort, Some(sort));
            assert_eq!(names(&search)[0], first);
        }
        // nothing is asked again: the page is sorted in the viewer
        assert!(search.take_commands().is_empty());
        assert!(search.web.pending.is_none());
        assert!(search.web_places_fell_back());
        assert_eq!(search.web_places_sort(), Sort::Relevance);
    }

    #[test]
    fn web_places_never_expands_requested_maturity_or_category() {
        let access = AgentAccess { max: 42, preferred: 42 };
        assert_eq!(
            maturity(
                Ratings {
                    pg: false,
                    mature: true,
                    adult: false
                },
                access
            ),
            None
        );
        assert_eq!(
            maturity(
                Ratings {
                    pg: true,
                    mature: true,
                    adult: true
                },
                access
            ),
            Some(Maturity::All)
        );
        assert_eq!(category_parameter(4), Some("store"));
        assert_eq!(category_parameter(14), None);
    }
}
