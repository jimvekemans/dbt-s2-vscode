//! The queries a client runs side by side: which of the four lanes each holds, the token
//! the client names a query by, and the sentence of a query that finds no lane free.
//! Every request the live worker holds and has not answered is here too, so that the
//! main thread can cancel it, and frees its lane when its answer is sent.

use std::collections::HashMap;
use std::sync::Arc;

use lsp_server::{ErrorCode, RequestId};
use s2_warehouse::{Channel, Lane, QUERY_LANES};

use crate::cancel_token::{CancelToken, KeepAlive, limit_of_keep_alive};
use crate::protocol::{PreviewParams, ScratchFileRunParams, ScratchRunParams};

/// What a client calls one query: `keepQueryAlive` and `closeQuery` name it, and the rows
/// kept for it are kept under it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct QueryToken(Arc<str>);

impl QueryToken {
    pub fn new(text: &str) -> QueryToken {
        QueryToken(Arc::from(text))
    }

    /// The name of a query whose request names none, from the first result id it
    /// has: no client can switch such a query's time limit.
    pub fn made_up(first_result_id: u32) -> QueryToken {
        QueryToken::new(&format!("dbt-s2-query-{first_result_id}"))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Where a query runs, and what names it.
#[derive(Debug, Clone)]
pub struct QuerySeat {
    pub lane: Lane,
    pub token: QueryToken,
}

impl QuerySeat {
    pub fn channel(&self) -> Channel {
        Channel::Query(self.lane)
    }

    /// The first lane keeps its session between queries, as the interactive one does;
    /// the others close theirs when their query ends, so that they do not stay on the
    /// warehouse.
    pub fn closes_its_session(&self) -> bool {
        self.lane != Lane::ALL[0]
    }
}

/// Why a query gets no lane.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NoSeat {
    #[error(
        "{} queries are running. Cancel one, or wait for one to end.",
        QUERY_LANES
    )]
    AllLanesTaken,
    #[error("The query token {0} names a query that is running already.")]
    NameTaken(String),
}

impl NoSeat {
    pub fn code(&self) -> ErrorCode {
        match self {
            NoSeat::AllLanesTaken => ErrorCode::RequestFailed,
            NoSeat::NameTaken(_) => ErrorCode::InvalidParams,
        }
    }
}

/// What a request that starts a query says of it: its name, its time limit, and whether
/// it starts with no limit.
pub struct QueryAsk {
    query_token: Option<String>,
    keep_alive: KeepAlive,
    timeout_seconds: u32,
}

impl QueryAsk {
    /// The time limit goes on the token, which owns it from then on.
    pub fn new_token(&self) -> Arc<CancelToken> {
        let limit = limit_of_keep_alive(self.keep_alive, self.timeout_seconds);
        Arc::new(CancelToken::with_limit(limit))
    }

    /// The name the client gave, else one made up from the query's first result id.
    pub fn name(&self, first_result_id: u32) -> QueryToken {
        match self.query_token.as_deref().filter(|name| !name.is_empty()) {
            Some(name) => QueryToken::new(name),
            None => QueryToken::made_up(first_result_id),
        }
    }
}

impl From<&PreviewParams> for QueryAsk {
    fn from(params: &PreviewParams) -> QueryAsk {
        QueryAsk {
            query_token: params.query_token.clone(),
            keep_alive: params.keep_alive.into(),
            timeout_seconds: params.timeout_seconds,
        }
    }
}

impl From<&ScratchRunParams> for QueryAsk {
    fn from(params: &ScratchRunParams) -> QueryAsk {
        QueryAsk {
            query_token: params.query_token.clone(),
            keep_alive: params.keep_alive.into(),
            timeout_seconds: params.timeout_seconds,
        }
    }
}

impl From<&ScratchFileRunParams> for QueryAsk {
    fn from(params: &ScratchFileRunParams) -> QueryAsk {
        QueryAsk {
            query_token: params.query_token.clone(),
            keep_alive: params.keep_alive.into(),
            timeout_seconds: params.timeout_seconds,
        }
    }
}

/// A query that has its lane: its request, the token that cancels it, and its seat.
pub struct Seated {
    pub id: RequestId,
    pub token: Arc<CancelToken>,
    pub seat: QuerySeat,
}

/// What a request that was handed to the live worker holds until it is answered.
enum Holds {
    /// A query, on its lane, under the name the client knows it by.
    Lane { lane: Lane, query: QueryToken },
    /// An explain or a profile, on the interactive channel.
    Plan,
    /// The look-up of another target's connection.
    Lookup,
}

struct Running {
    token: Arc<CancelToken>,
    holds: Holds,
}

/// The requests the live worker holds and has not answered, by id.
#[derive(Default)]
pub struct RunningRequests {
    requests: HashMap<RequestId, Running>,
}

impl RunningRequests {
    /// The lowest free lane for the query of this request, held until the request is
    /// answered. Refused when every lane is taken, or a query of that name runs.
    pub fn seat(
        &mut self,
        id: &RequestId,
        token: &Arc<CancelToken>,
        query: QueryToken,
    ) -> Result<QuerySeat, NoSeat> {
        if self.find_query(query.as_str()).is_some() {
            return Err(NoSeat::NameTaken(query.as_str().to_string()));
        }
        let lane = Lane::ALL
            .into_iter()
            .find(|lane| !self.holds_lane(*lane))
            .ok_or(NoSeat::AllLanesTaken)?;
        let holds = Holds::Lane {
            lane,
            query: query.clone(),
        };
        self.hold(id, token, holds);
        Ok(QuerySeat { lane, token: query })
    }

    /// A lane for a query that has no token yet: the token is made from what the
    /// request asks, and the query is named by the client or from `first_result_id`.
    pub fn seat_new(
        &mut self,
        id: &RequestId,
        ask: &QueryAsk,
        first_result_id: u32,
    ) -> Result<Seated, NoSeat> {
        let token = ask.new_token();
        let seat = self.seat(id, &token, ask.name(first_result_id))?;
        Ok(Seated {
            id: id.clone(),
            token,
            seat,
        })
    }

    pub fn insert_plan(&mut self, id: RequestId, token: Arc<CancelToken>) {
        self.hold(&id, &token, Holds::Plan);
    }

    pub fn insert_lookup(&mut self, id: RequestId, token: Arc<CancelToken>) {
        self.hold(&id, &token, Holds::Lookup);
    }

    fn hold(&mut self, id: &RequestId, token: &Arc<CancelToken>, holds: Holds) {
        let token = token.clone();
        self.requests.insert(id.clone(), Running { token, holds });
    }

    /// The request was answered: its lane is free.
    pub fn remove(&mut self, id: &RequestId) {
        self.requests.remove(id);
    }

    pub fn get(&self, id: &RequestId) -> Option<&Arc<CancelToken>> {
        self.requests.get(id).map(|running| &running.token)
    }

    /// The token of the running query the client knows by this name.
    pub fn find_query(&self, name: &str) -> Option<&Arc<CancelToken>> {
        self.requests
            .values()
            .find_map(|running| match &running.holds {
                Holds::Lane { query, .. } if query.as_str() == name => {
                    Some(&running.token)
                }
                _ => None,
            })
    }

    pub fn cancel_all(&self) {
        for running in self.requests.values() {
            running.token.cancel();
        }
    }

    /// A new explain or profile replaces the ones that run; queries go on.
    pub fn cancel_plans(&self) {
        for running in self.requests.values() {
            if matches!(running.holds, Holds::Plan) {
                running.token.cancel();
            }
        }
    }

    fn holds_lane(&self, lane: Lane) -> bool {
        self.requests.values().any(|running| {
            matches!(&running.holds, Holds::Lane { lane: held, .. } if *held == lane)
        })
    }

    /// How many lanes are taken.
    #[cfg(test)]
    pub fn lanes_taken(&self) -> usize {
        Lane::ALL
            .into_iter()
            .filter(|lane| self.holds_lane(*lane))
            .count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(number: i32) -> RequestId {
        RequestId::from(number)
    }

    fn token() -> Arc<CancelToken> {
        Arc::new(CancelToken::default())
    }

    fn seat(
        running: &mut RunningRequests,
        number: i32,
        name: &str,
    ) -> Result<QuerySeat, NoSeat> {
        running.seat(&id(number), &token(), QueryToken::new(name))
    }

    #[test]
    fn queries_take_the_lowest_free_lane_and_a_fifth_is_refused() {
        let mut running = RunningRequests::default();
        let lanes: Vec<usize> = (1..=4)
            .map(|number| {
                seat(&mut running, number, &format!("q{number}"))
                    .unwrap()
                    .lane
                    .index()
            })
            .collect();
        assert_eq!(lanes, [0, 1, 2, 3]);
        let refused = seat(&mut running, 5, "q5").unwrap_err();
        assert_eq!(refused, NoSeat::AllLanesTaken);
        assert_eq!(
            refused.to_string(),
            "4 queries are running. Cancel one, or wait for one to end."
        );
        assert_eq!(refused.code() as i32, ErrorCode::RequestFailed as i32);
        assert_eq!(running.lanes_taken(), 4);
    }

    #[test]
    fn a_lane_is_free_again_once_its_request_is_answered() {
        let mut running = RunningRequests::default();
        for number in 1..=4 {
            seat(&mut running, number, &format!("q{number}")).unwrap();
        }
        running.remove(&id(2));
        let taken = seat(&mut running, 6, "q6").unwrap();
        assert_eq!(taken.lane.index(), 1, "the lane that was freed");
        assert!(seat(&mut running, 7, "q7").is_err());
    }

    #[test]
    fn a_plan_holds_no_lane_and_only_plans_are_cancelled_by_a_plan() {
        let mut running = RunningRequests::default();
        let (plan, query) = (token(), token());
        running.insert_plan(id(1), plan.clone());
        running.seat(&id(2), &query, QueryToken::new("q")).unwrap();
        assert_eq!(running.lanes_taken(), 1);
        running.cancel_plans();
        assert!(plan.is_cancelled() && !query.is_cancelled());
        running.cancel_all();
        assert!(query.is_cancelled());
    }

    #[test]
    fn a_running_query_is_found_by_the_name_the_client_gave_it() {
        let mut running = RunningRequests::default();
        let query = token();
        running
            .seat(&id(1), &query, QueryToken::new("a-uuid"))
            .unwrap();
        assert!(Arc::ptr_eq(running.find_query("a-uuid").unwrap(), &query));
        assert!(running.find_query("another").is_none());
        let again = seat(&mut running, 2, "a-uuid").unwrap_err();
        assert_eq!(again, NoSeat::NameTaken("a-uuid".to_string()));
        assert_eq!(again.code() as i32, ErrorCode::InvalidParams as i32);
        running.remove(&id(1));
        assert!(running.find_query("a-uuid").is_none());
    }

    #[test]
    fn only_the_first_lane_keeps_its_session() {
        let first = QuerySeat {
            lane: Lane::ALL[0],
            token: QueryToken::new("a"),
        };
        let second = QuerySeat {
            lane: Lane::ALL[1],
            token: QueryToken::new("b"),
        };
        assert!(!first.closes_its_session());
        assert!(second.closes_its_session());
        assert_eq!(second.channel(), Channel::Query(Lane::ALL[1]));
    }

    #[test]
    fn a_query_without_a_name_gets_one_made_from_its_result_id() {
        let ask = QueryAsk {
            query_token: None,
            keep_alive: KeepAlive::Off,
            timeout_seconds: 60,
        };
        assert_eq!(ask.name(7).as_str(), "dbt-s2-query-7");
        let named = QueryAsk {
            query_token: Some("abc".to_string()),
            ..ask
        };
        assert_eq!(named.name(7).as_str(), "abc");
    }
}
