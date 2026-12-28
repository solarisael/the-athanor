use std::sync::Arc;

use axum::Json;
use axum::extract::{Request, State};
use house_runtime::House;
use proof_gate::{Query, Receipt, Record};
use protocol::{Failure, FailureClass};
use serde::de::DeserializeOwned;

use crate::access::{Rejection, invalid, reject};

pub(super) async fn record(
    State(house): State<Arc<House>>,
    request: Request,
) -> Result<Json<Receipt>, Rejection> {
    let input = body(request, Record::validate).await?;
    house.record_proof(input).await.map(Json).map_err(|_| {
        reject(Failure::new(
            FailureClass::OutcomeUnknown,
            "proof_write_failed",
            "host",
            "Could not confirm proof receipt",
        ))
    })
}

pub(super) async fn query(
    State(house): State<Arc<House>>,
    request: Request,
) -> Result<Json<Vec<Receipt>>, Rejection> {
    let input = body(request, Query::validate).await?;
    house.query_proofs(input).await.map(Json).map_err(|_| {
        reject(Failure::new(
            FailureClass::Unavailable,
            "proof_read_failed",
            "host",
            "Could not read proof receipts",
        ))
    })
}

async fn body<T: DeserializeOwned>(
    request: Request,
    validate: fn(&T) -> anyhow::Result<()>,
) -> Result<T, Rejection> {
    let input = crate::read_json(
        request,
        "Proof",
        "invalid_proof",
        "Expected a proof JSON request",
    )
    .await?;

    validate(&input).map_err(|error| reject(invalid("invalid_proof", &error.to_string())))?;
    Ok(input)
}
