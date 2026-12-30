# Korean-listed fund references

This is the verified Korean-listed subset of [`data/funds.csv`](../data/funds.csv), not a fund catalog. A reference is the closest liquid instrument for measuring the cited exposure, not a claim that two funds have the same fees, currency risk, or NAV. The Korean stock references are [KODEX 200 (069500)](https://m.samsungfund.com/etf/product/view.do?id=2ETF01) and [KODEX 코스닥 150 (229200)](https://m.samsungfund.com/etf/product/view.do?id=2ETF54).

**Checked 2026-12-30.** The ticker, index and target multiple came from the issuer pages below. Verification used Yahoo adjusted closes for the last year ending December 29, excluding the incomplete final week. For a US reference, pair the Korean close with the latest prior US close. Convert unhedged US references to KRW with Yahoo `KRW=X`; for a currency-hedged fund, compare with the FX-removed reference return. A match needed at least 20 returns, a slope within 15% of the stated multiple, and R² of at least 0.70. Non-overlapping two-week returns (26 observations instead of 52) are shown where weekly returns did not pass. The runtime beta uses the accepted reference's own currency without FX moves; it does not use these historical tracking slopes as input betas.

| Yahoo ticker | Issuer product and tracked index | Reference | Multiple | Verification (slope; R²) |
| --- | --- | --- | ---: | --- |
| `379800.KS` | [KODEX 미국S&P500](https://m.samsungfund.com/etf/product/view.do?id=2ETFE4), S&P 500 | `SPY` | 1 | 1w 0.868; 0.857 |
| `379810.KS` | [KODEX 미국나스닥100](https://m.samsungfund.com/etf/product/view.do?id=2ETFE3), Nasdaq-100 | `QQQ` | 1 | 2w 0.974; 0.910 |
| `449180.KS` | [KODEX 미국S&P500(H)](https://m.samsungfund.com/etf/product/view.do?id=2ETFI3), S&P 500, hedged | `SPY` | 1 | 1w 0.896; 0.874 |
| `449190.KS` | [KODEX 미국나스닥100(H)](https://m.samsungfund.com/etf/product/view.do?id=2ETFI2), Nasdaq-100, hedged | `QQQ` | 1 | 2w 0.956; 0.915 |
| `360750.KS` | [TIGER 미국S&P500](https://investments.miraeasset.com/tigeretf/ko/product/search/detail/index.do?ksdFund=KR7360750004), S&P 500 | `SPY` | 1 | 1w 0.862; 0.844 |
| `133690.KS` | [TIGER 미국나스닥100](https://investments.miraeasset.com/tigeretf/ko/product/search/detail/index.do?ksdFund=KR7133690008), Nasdaq-100 | `QQQ` | 1 | 2w 0.969; 0.910 |
| `448290.KS` | [TIGER 미국S&P500(H)](https://investments.miraeasset.com/tigeretf/ko/product/search/detail/index.do?ksdFund=KR7448290007), S&P 500 Total Return, hedged | `SPY` | 1 | 1w 0.885; 0.871 |
| `448300.KS` | [TIGER 미국나스닥100(H)](https://investments.miraeasset.com/tigeretf/ko/product/search/detail/index.do?ksdFund=KR7448300004), Nasdaq-100, hedged | `QQQ` | 1 | 2w 0.953; 0.915 |
| `102110.KS` | [TIGER 200](https://investments.miraeasset.com/tigeretf/ko/product/search/detail/index.do?ksdFund=KR7102110004), KOSPI 200 | `069500.KS` | 1 | 1w 1.003; 1.000 |
| `232080.KS` | [TIGER 코스닥150](https://investments.miraeasset.com/tigeretf/ko/product/search/detail/index.do?ksdFund=KR7232080002), KOSDAQ 150 | `229200.KS` | 1 | 1w 0.998; 0.999 |
| `122630.KS` | [KODEX 레버리지](https://m.samsungfund.com/etf/product/view.do?id=2ETF25), KOSPI 200 | `069500.KS` | 2 | 1w 2.029; 0.992 |
| `114800.KS` | [KODEX 인버스](https://m.samsungfund.com/etf/product/view.do?id=2ETF20), F-KOSPI 200 | `069500.KS` | −1 | 1w −0.964; 0.980 |
| `252670.KS` | [KODEX 200선물인버스2X](https://m.samsungfund.com/etf/product/view.do?id=2ETF70), F-KOSPI 200 | `069500.KS` | −2 | 1w −1.913; 0.952 |
| `233740.KS` | [KODEX 코스닥150 레버리지](https://m.samsungfund.com/etf/product/view.do?id=2ETF56), KOSDAQ 150 | `229200.KS` | 2 | 1w 2.042; 0.993 |
| `251340.KS` | [KODEX 코스닥150선물 인버스](https://m.samsungfund.com/etf/product/view.do?id=2ETF67), F-KOSDAQ 150 | `229200.KS` | −1 | 1w −0.961; 0.976 |
| `132030.KS` | [KODEX 골드선물(H)](https://m.samsungfund.com/etf/product/view.do?id=2ETF24), S&P GSCI Gold Total Return, hedged | `GLD` | 1 | 2w 0.947; 0.921 |
| `308620.KS` | [KODEX 미국10년국채선물](https://m.samsungfund.com/etf/product/view.do?id=2ETFB4), S&P US 10-Year Treasury Note Futures KRW Excess Return | `IEF` | 1 | 2w 0.864; 0.878 |
| `484790.KS` | [KODEX 미국30년국채액티브(H)](https://m.samsungfund.com/etf/product/view.do?id=2ETFN5), KEDI-KAP US Treasury 20+ Year Total Return, hedged | `TLT` | 1 | 1w 0.941; 0.916 |
| `261240.KS` | [KODEX 미국달러선물](https://m.samsungfund.com/etf/product/view.do?id=2ETF73), KRX US Dollar Futures | `KRW=X` | 1 | 2w 0.913; 0.862 |
| `261250.KS` | [KODEX 미국달러선물 레버리지](https://m.samsungfund.com/etf/product/view.do?id=2ETF74), KRX US Dollar Futures | `KRW=X` | 2 | 2w 1.819; 0.884 |
| `261270.KS` | [KODEX 미국달러선물 인버스](https://m.samsungfund.com/etf/product/view.do?id=2ETF75), KRX US Dollar Futures | `KRW=X` | −1 | 2w −0.949; 0.906 |
| `261260.KS` | [KODEX 미국달러선물 인버스2X](https://m.samsungfund.com/etf/product/view.do?id=2ETF76), KRX US Dollar Futures | `KRW=X` | −2 | 2w −1.857; 0.876 |
| `449170.KS` | [TIGER KOFR금리액티브(합성)](https://investments.miraeasset.com/tigeretf/ko/product/search/detail/index.do?ksdFund=KR7449170000), KOFR Index | `423160.KS` | 1 | 2w 0.954; 0.794 |

The gold, Treasury, currency and KOFR rows are tagged non-stock. The KOFR reference is the earlier-listed [KODEX KOFR금리 액티브(합성)](https://m.samsungfund.com/etf/product/view.do?id=2ETFG6), which also uses the KOFR Index. The reverse comparison (KODEX on TIGER) failed at 0.833 over two weeks; the reference is not remapped. [KODEX CD금리액티브(합성) (459580)](https://m.samsungfund.com/etf/product/view.do?id=2ETFJ8), which uses the KAP CD index, was not mapped to [TIGER CD금리투자KIS(합성) (357870)](https://investments.miraeasset.com/tigeretf/ko/product/search/detail/index.do?ksdFund=KR7357870005): the distinct CD index was not a close enough reference (two-week slope 0.645, R² 0.690).
