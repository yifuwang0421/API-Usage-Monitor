use async_trait::async_trait;

use crate::cache;
use crate::models::{Metric, MetricKind, Status, UsageSnapshot, Vendor};
use crate::proxy;
use crate::providers::Provider;
use crate::secrets;

/// Kimi (Moonshot) 余额查询
/// GET https://api.moonshot.cn/v1/users/me/balance
/// Authorization: Bearer <key>
/// 响应示例: { "code": 0, "data": { "available_balance": 12.34, "balance": 15.0,
///   "reserved_balance": 2.66, "voucher_balance": 0.0 } }
pub struct KimiProvider;

#[derive(serde::Deserialize)]
struct BalanceResp {
    data: Option<BalanceData>,
    #[serde(default)]
    error: Option<MoonError>,
}
#[derive(serde::Deserialize)]
struct BalanceData {
    #[serde(default)]
    available_balance: f64,
}
#[derive(serde::Deserialize)]
struct MoonError {
    #[serde(default)]
    message: String,
}

#[async_trait]
impl Provider for KimiProvider {
    fn vendor(&self) -> Vendor {
        Vendor::Kimi
    }

    async fn fetch(&self) -> UsageSnapshot {
        let v = Vendor::Kimi;
        let key = match secrets::load_key(v) {
            Some(k) => k,
            None => return UsageSnapshot::not_configured(v),
        };

        let client = proxy::build_client();

        let res = client
            .get("https://api.moonshot.cn/v1/users/me/balance")
            .bearer_auth(&key)
            .send()
            .await;

        match res {
            Ok(r) => match r.json::<BalanceResp>().await {
                Ok(body) => {
                    if let Some(data) = body.data {
                        let balance = data.available_balance;
                        // 记录历史用于趋势
                        cache::append_history(&v, "balance", balance);
                        let trend = cache::read_history(&v, "balance", 24);
                        UsageSnapshot {
                            vendor: v,
                            label: v.label().into(),
                            brand_color: v.brand_color().into(),
                            metrics: vec![Metric {
                                key: "balance".into(),
                                display_name: "账户余额".into(),
                                kind: MetricKind::Balance {
                                    amount: balance,
                                    currency: "CNY".into(),
                                },
                                resets_at: None,
                                trend,
                                category: None,
                            }],
                            last_updated: chrono::Utc::now().timestamp(),
                            status: Status::Ok,
                            error: None,
                            daily_usage: None,
                            model_usage: None,
                        }
                    } else {
                        UsageSnapshot::error(
                            v,
                            body.error
                                .map(|e| e.message)
                                .unwrap_or_else(|| "响应缺少 data 字段".into()),
                        )
                    }
                }
                Err(e) => UsageSnapshot::error(v, format!("解析失败: {e}")),
            },
            Err(e) => {
                log::error!("[{v:?}] /users/me/balance 请求失败: {e:?}");
                UsageSnapshot::error(v, format!("请求失败: {e:?}"))
            }
        }
    }
}
