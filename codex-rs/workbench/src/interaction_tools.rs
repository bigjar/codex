//! Host persistence/UI adapters. Native control execution belongs to Codex core.
use crate::runtime::RunContext;
use anyhow::{Result, ensure};
use codex_protocol::plan_tool::UpdatePlanArgs;
use codex_protocol::request_user_input::{
    RequestUserInputAnswer, RequestUserInputQuestion, RequestUserInputResponse,
};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub(crate) fn plan(args: Value, legacy: bool) -> Result<UpdatePlanArgs> {
    let args = if legacy {
        json!({"plan":args["items"].as_array().map(|items| items.iter().map(|item|
            json!({"step":item["content"],"status":item["status"]})).collect::<Vec<_>>())})
    } else {
        args
    };
    let args: UpdatePlanArgs = serde_json::from_value(args)?;
    ensure!(
        args.plan.len() <= 50
            && args
                .plan
                .iter()
                .all(|item| !item.step.is_empty() && item.step.len() <= 1500),
        "Todo 格式无效"
    );
    Ok(args)
}

pub(crate) fn save_plan(ctx: &RunContext, args: &UpdatePlanArgs) -> Result<Value> {
    let items = args
        .plan
        .iter()
        .map(|item| json!({"content":item.step,"status":item.status}))
        .collect::<Vec<_>>();
    let value = json!({"items":items,"thread_id":ctx.request.thread_id});
    ctx.app
        .store
        .put("todo", &ctx.request.thread_id, value.clone())?;
    ctx.emit(json!({"kind":"plan_update","items":items,"explanation":args.explanation}))?;
    Ok(value)
}

/// Fill only fields absent from the historical API, then use official types.
pub(crate) fn questions(mut value: Value) -> Result<Vec<RequestUserInputQuestion>> {
    if let Some(questions) = value.as_array_mut() {
        for question in questions {
            if let Some(question) = question.as_object_mut() {
                question.entry("header").or_insert(json!(""));
                question.entry("options").or_insert(json!([]));
                if let Some(options) = question.get_mut("options").and_then(Value::as_array_mut) {
                    for option in options {
                        if let Some(option) = option.as_object_mut() {
                            option.entry("description").or_insert(json!(""));
                        }
                    }
                }
            }
        }
    }
    let questions: Vec<RequestUserInputQuestion> = serde_json::from_value(value)?;
    validate_questions(&questions)?;
    Ok(questions)
}

pub(crate) fn validate_questions(questions: &[RequestUserInputQuestion]) -> Result<()> {
    let mut ids = HashSet::new();
    ensure!((1..=3).contains(&questions.len()), "问题数量必须为1至3个");
    for question in questions {
        ensure!(
            !question.id.trim().is_empty()
                && ids.insert(&question.id)
                && !question.question.trim().is_empty()
                && !question.is_secret,
            "问题 ID 必须唯一非空，正文不能为空；此界面不接收秘密信息"
        );
        let options = question.options.as_deref().unwrap_or_default();
        let mut labels = HashSet::new();
        ensure!(
            options.len() <= 3
                && options
                    .iter()
                    .all(|option| !option.label.trim().is_empty() && labels.insert(&option.label)),
            "问题选项无效"
        );
    }
    Ok(())
}

pub(crate) fn ui_questions(questions: &[RequestUserInputQuestion]) -> Value {
    json!(
        questions
            .iter()
            .map(|q| json!({
                "id":q.id,"header":q.header,"question":q.question,
                "options":q.options.as_deref().unwrap_or_default()
            }))
            .collect::<Vec<_>>()
    )
}

/// Validate before consuming the pending interaction, so a bad answer is retryable.
pub(crate) fn response(questions: &Value, body: &Value) -> Result<RequestUserInputResponse> {
    let questions = self::questions(questions.clone())?;
    let answers = body["answers"]
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("缺少回答"))?;
    ensure!(
        answers.len() == questions.len(),
        "请回答全部问题且不要添加未知问题"
    );
    let mut result = HashMap::new();
    for question in questions {
        let answer = answers
            .get(&question.id)
            .and_then(Value::as_str)
            .filter(|answer| !answer.trim().is_empty())
            .ok_or_else(|| anyhow::anyhow!("请回答全部问题"))?;
        result.insert(
            question.id,
            RequestUserInputAnswer {
                answers: vec![answer.to_owned()],
            },
        );
    }
    Ok(RequestUserInputResponse { answers: result })
}

pub(crate) async fn ask(ctx: &RunContext, questions: Value, call: &str) -> Result<Value> {
    let questions = self::questions(questions)?;
    ctx.interact(
        "user_question",
        json!({"call_id":call,"questions":ui_questions(&questions)}),
    )
    .await
}
