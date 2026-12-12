# Which jobs deserve the first five places?

Research and reproduction notes for Job Index, 12 December 2026

A developer looking for backend work has two questions. *Would I want to do this work?* and *Does my experience give me a credible case for it?* A posting can score well on either alone. A web checkout job can mention payments, distributed systems and APIs while asking the new hire to own browser accessibility. An excellent Java match can still require an office the applicant cannot reach. The opening paragraph of a job ad is often about the company.

For this app, first honor explicit search constraints. Within the resulting pool, compare the work and requirements with evidence from the résumé. Keep stated preferences, freshness and feedback visible. Check the five delivered results as well as the candidates selected for deeper review. A result worth reading is the present target. Interview probability would need different data.

[Interactive examples](../evidence/2026-12-12-ranking.html) · [Evaluation protocol](../evidence/2026-12-12-ranking-plan.md) · [Measured results and commands](../evidence/2026-12-12-ranking.md) · [Implementation](matching.md) · [Synthetic judgments](../tests/fixtures/vacancies.json)

## How to read the evidence

This is a targeted review of primary papers, industry reports and released artifacts, including searches for person–job fit, two-sided recommendation, job search, job ranking, qualification extraction, hard negatives and retrieval evaluation. I prioritized the job seeker direction, explicit experiments and reproducible inputs. Some studies optimize a different side of the market. I include them where they isolate a useful technique or a measurement pitfall. A platform A/B test, a classifier's area under the ROC curve, a human ranking correlation and a discounted ranking score have different denominators. No cross-paper leaderboard is defensible.

## What should carry weight?

The most useful explicit coefficient table I found is in [Bied et al., *A Job I Like or a Job I Can Get*, Section 3 and equation 14](https://arxiv.org/pdf/2603.21699#page=23). In two experiments with the French public employment service, the authors distinguish worker preferences from the chances an application succeeds. Their interpretable preference baseline takes a weighted sum of compatibility scores between 0 and 1.

| Signal in that baseline | Published coefficient | Interpretation here |
| --- | ---: | --- |
| Occupation | 0.332 | Compare the actual function with the requested role. A generic software title says little about specialization. |
| Occupational skills | 0.332 | Look for required skills and evidence of doing the work. A technology in a company-wide blurb is weak evidence. |
| Mobility | 0.100 | Use verified location and arrangement. Work style alone cannot prove commute feasibility. |
| Reservation wage | 0.066 | A salary floor can conflict with a confirmed ceiling. A lower bound cannot establish a ceiling. |
| Diploma, hours, licence, language and years in occupation | 0.033 each | Most are unobserved here. Compare explicit evidence only. The age of a company says nothing about required experience. |
| Contract duration and type | 0.003 | Leave absent data unknown. |

The printed weights sum to 0.998. These are the paper's transparent approximation, with some production nonlinearities omitted. They were not fitted to U.S. engineering jobs. The same paper's [Appendix E, Figure E1](https://arxiv.org/pdf/2603.21699#page=57) reports test recall@100 around 5% with fixed weights, below 20% after optimizing the same variables, and 57.5% with the richer neural specification. Those systems have different feature sets. The paper's modeled welfare comparison also favors combining preference and opportunity. It does not justify copying these numbers into a desktop app, estimating an applicant's hiring probability or inferring qualification from historical rejection.

**Reproduction boundary.** Rebuilding the preference score requires ten normalized comparisons and real preference and vacancy fields. Reproducing the experiment additionally requires the employment service records, exposure randomization and outcomes. Here the transferable idea is to separate intent and evidence and to measure the value of additional fields. The [Job Index weights](matching.md#why-separate-retrieval-and-review) are local engineering choices.

## Industry systems in the job seeker direction

| Source and experiment | Result reported by that source | Reproduction and transfer |
| --- | --- | --- |
| [Kenthapadi et al., LinkedIn, RecSys 2017, p. 2](https://theory.stanford.edu/~kngk/papers/personalizedJobRecommendationSystemAtLinkedIn-RecSys2017.pdf#page=2) | A generalized linear mixed model with global, member and job coefficients was associated with 20–40% more daily applications after deployment. A separate system redistributed exposure to employers. | A real reproduction needs interaction histories across members and jobs. Start a new applicant with content, keep feedback small when sparse, and do not optimize employer exposure for an individual. |
| [Li et al., *Deep Job Understanding at LinkedIn*, Section 4](https://arxiv.org/pdf/2006.12425#page=3) | Standardizing professional entities and collecting corrections reduced manual targeting-skill additions by 33.75% compared with training without feedback. They also report +1.92% on-site applies and +2.66% saves with professional entity features. | Recreate normalization tests with aliases, near misses and corrections. Reproducing the lifts requires their recruiter and member traffic. Preserve the original text behind a normalized concept. |
| [Liu et al., *LinkSAGE*, Tables 4, 6 and 7](https://arxiv.org/pdf/2402.13430#page=7) | Skill and interaction graphs improved qualified applications by 2.2% and reduced dismissals per apply by 6% in Jobs You May Be Interested In. A different Premium experiment reported +1.0% positive responses. | Different labels even inside the same company. A graph embedding needs many linked members and postings, sampled neighbors and fresh graph snapshots. A single-user index lacks that population. Use explicit feedback on shown jobs, never unshown jobs as negatives. |
| [Wu, Pang and Cai, Indeed, RecSys in HR 2024, Tables 1–2](https://ceur-ws.org/Vol-3788/RecSysHR2024-paper_6.pdf#page=3) | In an email retrieval experiment, application volume rose 2.06%. Changes in positive connections and outcomes were not significant. Their intermediate recall changes for applications, connections and outcomes were +0.85%, +0.76% and +0.71%, respectively, all marked significant. | Log a bounded candidate set at the time of the decision and join to outcomes later. For offline replay, compare which viable jobs survived discovery, review preparation and final selection. A later business rule can remove the biggest gain. |
| [Borisyuk et al., *Semantic Search at LinkedIn*, Table 1 and Section 3](https://arxiv.org/pdf/2602.07309#page=4) | In relevance-only job search, ordinal supervision yielded NDCG@10 of 0.7583. Soft targets reached 0.8420. In a later cumulative step, a pairwise ranking loss took 0.8718 to 0.8772. The final 0.9432 includes a model upgrade, teacher distillation and 40× data. | The oracle scores a query and a job. It is not a human label of fit to a résumé. Their list training mixes top retrieval results with random documents. Recreate the hard comparisons and graded targets locally. Leave unknowns neutral and avoid distilling preferences from clicks alone. |
| [LinkedIn Engineering, JUDE](https://www.linkedin.com/blog/engineering/ai/jude-llm-based-representation-learning-for-linkedin-job-recommendations) | This production report describes separate encoders for matching, expensive cross-encoder supervision, and a combination of classification, contrastive and robustness losses. It reports +2.07% qualified applications, −5.13% dismissals per apply and +1.91% applications after launch. | Industry report, distinct from the papers. Reproduction requires proprietary training examples and exposures. A useful pattern is to reuse job representations by content revision and reserve pairwise review for a small budget. |

The platform lifts above are relative effects in those deployments where reported that way. They supply neither universal percentages for an individual skill nor calibrated probabilities for an individual applicant.

## What the résumé matching papers actually test

### Graded ranking and hard alternatives

[Yu, Zhang and Yu, ConFit, Tables 1–3](https://arxiv.org/pdf/2401.16349#page=5) separate three tasks. Ranking résumés for a vacancy, ranking vacancies for a résumé and classifying a pair have different targets. The job-ranking experiment fills lists of 100 with random items when observed labels run out and excludes test or validation entities from training. In the smaller encoder comparison, BERT-based ConFit scores 45.67 against BM25's 43.15 on IntelliPro and 41.65 against 31.18 on AliYun for job NDCG@10 on a 100-point scale. Raw BERT embeddings score only 3.62 and 12.63. Field augmentation and contrastive supervision matter. The study has 120 and 300 job-ranking queries respectively. Random negatives can make success look easier than choosing between five similar senior backend openings.

[Yu et al., ConFit v2, ACL Findings 2025, Sections 3–4, Tables 1–3](https://aclanthology.org/2025.findings-acl.661.pdf#page=5) describe a more useful test of near misses. Read the **Rank Job** columns. The Recruiting set includes English and Chinese, with interview decisions. AliYun uses Chinese postings and résumés. The Jina-v2-base comparison below is on the paper's 100-point scale.

| Training variant | Recruiting recall@10 | Recruiting NDCG@10 | AliYun recall@10 | AliYun NDCG@10 |
| --- | ---: | ---: | ---: | ---: |
| ConFit | 76.50 | 52.57 | 72.39 | 56.12 |
| Revised base | 85.58 | 64.91 | 78.70 | 65.45 |
| Add hypothetical résumé | 90.25 | 70.22 | 81.16 | 67.63 |
| Add runner-up mining | 94.25 | 73.32 | 80.49 | 68.02 |

The last step actually loses 0.67 recall points on AliYun while gaining 0.39 NDCG points. The average lift in an abstract is a poor substitute for the deployment metric.

To repeat their procedure, preserve the released split and field preprocessing, generate a reference résumé from each job, train the base bi-encoder, use cosine similarity to sample negatives in the top 3–4% band, retrain and report both ranking directions across three runs. They used GPT-4o-mini for references, batch size 4, two hard negatives per batch, learning rate 0.00001, FAISS and an 80 GB A100. The [authors' implementation and data format](https://github.com/jasonyux/ConFit-v2) describe the separate ranking files. The proprietary Recruiting labels and a matching training setup were unavailable in this experiment. A generated ideal résumé must never become a claim about an actual person. Use nearby technical roles as test distractors here. Do not mark an unseen second-place job as rejected.

### A human comparison we can run

[Vanetik and Kogan, *Information* 2023, Sections 2, 4–6, Table 8](https://www.mdpi.com/2078-2489/14/8/468) use an especially relevant direction. Two reviewers order five software developer vacancies for each of 30 CVs. The authors report Spearman correlations of 0.2262 for Okapi BM25, 0.4192 for character n-grams of full texts, and 0.5908 using full CVs and extractive vacancy summaries. The latter uses sentence selection with BERT and at most ten sentences. The source describes lowercase, number removal, character lengths one to three and Manhattan distance. Losing numbers is risky for a production ranking rule where experience minima matter.

The [released files](https://github.com/NataliaVanetik/vacancy-resume-matching-dataset/tree/7ee8f043c6e31ee94cb67f5e60b069901b533adf) let us replay the human task and two full-text controls. The annotation filename says vacancies, although the first axis is a CV. The arrays list the vacancy IDs in preference order. Invert each permutation into ranks indexed by vacancy, average the valid reviewers' positions, and use midranks for ties. The first reviewer repeats one vacancy in rows 9 and 28. Exclude those rows for the two-reviewer comparison and show the single-valid-reviewer sensitivity check. Compare to unpersonalized file order and mean ranks learned from the other complete CVs. All candidates see the same five jobs, so a generic ordering can be surprisingly competitive.

The [benchmark script](../scripts/rank_bench.py) uses raw character counts and a documented BM25 variant. It also checks the effect of normalizing those counts to unit L1 and L2 lengths, of permuting the five jobs, and of assigning the wrong résumé to each set of judgments. The paper does not fully specify all preprocessing, aggregation and baseline parameters. Its best model's BERT sentence summaries were not part of this replay. The measured correlations are therefore a method check on released data, not a claim to have recreated Table 8. Only the aggregate results and code belong in the app repository.

### A public embedding result we could rerun

[Jouanneau, Hoffmann, Jouffroy and Palyart, Malt, Section 3](https://arxiv.org/pdf/2611.09178#page=4) built a multilingual benchmark for freelance retrieval. They used Gemini 2.5 Pro for synthetic profiles and Gemini 3.5 Flash-Lite for judgments. Three human annotators audited 80 brief–profile pairs. In the [release](https://huggingface.co/datasets/MaltCommunity/fair-freelancer-retrieval/tree/64dc2d0b9f108cdd2563ead0cd4e66f1603df8b0) each of 200 project briefs has a grade from −2 to 3 for each of 4,019 profiles. This unusually complete matrix removes the need to treat unlabeled pairs as negatives. It still measures the annotating model's idea of skill fit. It says little about an applicant's personal interest, work authorization or willingness to relocate.

**Replaying the paper.** We chose the 33-million parameter Arctic Embed S, small enough for a laptop. [Table 5](https://arxiv.org/pdf/2611.09178#page=10) gives six minutes for this row on an Intel Core i7-12700H, batch size 32. Using [Snowflake's documented encoding](https://huggingface.co/Snowflake/snowflake-arctic-embed-s), the [local experiment](../scripts/rank_semantic.py) prepends the retrieval instruction to the 200 queries only, truncates to 512 tokens, normalizes the CLS vectors and sorts all 4,019 candidates by dot product for each query. No sampling, fine-tuning, chat or classifier calls. The backend here is the official FP32 ONNX export on the CPU. The paper's exact runtime, tokenizer revision and scoring code could not be established.

| Original direction, full briefs at ten | Published | Local replay | 95% interval over briefs |
| --- | ---: | ---: | ---: |
| Precision, grade ≥1 | 0.69 | 0.6910 | 0.6500–0.7285 |
| Mean reciprocal rank of the first grade ≥1 | 0.84 | 0.8362 | 0.7936–0.8769 |
| NDCG, printed equation | 0.54 | 0.4691 | 0.4314–0.5048 |
| NDCG with linear gain, follow-up | — | 0.5373 | 0.4996–0.5730 |

The first two results agree at the paper's precision. The third has a consequential definition issue. [Equation 3](https://arxiv.org/pdf/2611.09178#page=8) gives a positive grade of three seven times the gain of grade one. The text also mentions [pytrec_eval](https://github.com/cvangysel/pytrec_eval). Its underlying [trec_eval implementation of ndcg_cut](https://github.com/usnistgov/trec_eval/blob/de6a29f/m_ndcg_cut.c#L59-L70) instead uses the positive relevance value directly. On the same ranked lists, that gives 0.5373, which rounds to 0.54. This is a post-hoc sensitivity check. It does not establish which implementation or label mapping the authors used. Job Index keeps the printed exponential definition throughout the app comparisons. We report severe mismatches separately because either gain function assigns the same zero credit to neutral and negative labels.

**Turning it around.** The applicant is the query here. The [transfer experiment](../evidence/2026-12-12-transfer-plan.md) reverses the matrix, holds out profiles, tests a mismatched résumé control and separately compares people with the same occupation headline. A local lexical ranker beat the standalone encoder in this direction. Adding a bounded cosine bonus helped on the external synthetic benchmark, with a much smaller, uncertain change on the J1 judge profiles. The [results](../evidence/2026-12-12-ranking.md) include both cases. A future encoder experiment should cache posting vectors at index time and test on unseen companies and human preferences. Encoding hundreds of descriptions in response to typing is too costly.

### What happens when the model chooses its own weights?

[Hoffmann et al., Malt, RecSys in HR 2025, Figure 1](https://ceur-ws.org/Vol-4046/RecSysHR2025-paper_4.pdf#page=4) manipulated individual attributes of synthetic freelance profiles. On Gemini 2.0's ten-point scale, the largest observed changes from the reference were −2.25 for experience, −1.19 for reputation, −0.69 for skills, −0.52 for rate and −0.50 for remote work. These are maximum effects of the tested changes, not percentages that add to one. A linear model explained 90% of the variation in the LLM's scores. That measures predictability of the model, not accuracy against employers. The authors also found differences across intersections of demographic groups. A useful reproduction is to change one relevant or irrelevant field at a time and audit the direction of the score. Marketplace reputation and demographics have no place in this applicant's local features.

### Evidence from the other side of the market

- [Zhu et al., PJFNN, Tables 5–6](https://arxiv.org/pdf/1810.04040#page=11) compare requirement and experience representations learned from a technology company's applications. In the balanced real-outcome experiment, ROC AUC is 0.75852 versus 0.71507 for gradient boosted trees. Synthetic negatives were easier, and the authors discuss a partial hiring freeze affecting outcomes. A replay needs both accepted and failed applications by time period. Transfer the comparison between requirement and experience text, without treating every unsuccessful application as poor fit.
- [Lavi et al., Randstad, conSultantBERT, Table 1](https://arxiv.org/pdf/2109.06501#page=5) classify consultant contact versus rejection without contact, using 274,407 pairs. Generic BERT plus cosine scores 0.5325 ROC AUC, TF-IDF plus cosine 0.5730 and their supervised bi-encoder regressor plus cosine 0.8459. A rerun would require the same sampling and contact labels. No conclusion about a particular user's top five follows from this binary test.
- [Wilson and Caliskan, résumé retrieval audit](https://arxiv.org/pdf/2407.20371) study over 500 résumés, 500 job descriptions and nine occupations. They report a significant preference for White-associated names in 85.1% of the evaluated cases. This concerns simulated employer screening. For the applicant-side tool, exclude name, contact details and identity cues from scoring features, check that name swaps leave the ordering unchanged, and avoid learning from employer decisions as if they were neutral truth. A name-invariance test alone cannot rule out proxy bias.

## Retrieval and fusion

[Zaragoza et al., Microsoft at TREC 13](https://www.microsoft.com/en-us/research/wp-content/uploads/2004/01/Microsoft-Cambridge-at-TREC-2004-Web-and-HARD-track.pdf#page=5) combine field frequencies before saturation, so repeating a word in title and body does not buy two full scores. The original app already used this BM25F idea. Its title multiplier of 3, body multiplier of 1, length parameters 0.30 and 0.65, and saturation constant 1.2 are app parameters. Rare mentions in boilerplate can still dominate a small pool.

[Cormack, Clarke and Büttcher, SIGIR 2009](https://cormack.uwaterloo.ca/cormack/cormacksigir09-rrf.pdf) sum the reciprocal of a constant plus each rank. Their pilot fixed the constant at 60. The previous app's fusion gives role rank twice the vote of lexical rank and discounts a known arrangement mismatch by 35%. Neither adjustment comes from the paper. At five jobs, the ratio between ranks one and five in a single vote is only 65/61. A tiny difference in text can count as much as a large difference once both become a one-position change. A downstream lexicographic seniority bucket can override every other feature.

[Bruch, Gai and Ingber, *An Analysis of Fusion Functions for Hybrid Retrieval*](https://arxiv.org/abs/2210.11934) find a tuned convex score combination competitive across domains and RRF parameter-sensitive. They study lexical plus semantic retrieval. That supports testing bounded score combinations here, with a baseline and ablations, without assuming the same best coefficient.

## Can we learn weights from local examples?

[Burges et al., RankNet, ICML 2005](https://www.microsoft.com/en-us/research/wp-content/uploads/2005/08/icml_ranking.pdf) train on differences in scores between ordered pairs. [Burges, *From RankNet to LambdaRank to LambdaMART*](https://www.microsoft.com/en-us/research/wp-content/uploads/2016/02/MSR-TR-2010-82.pdf) explains the later use of metric changes to emphasize swaps near the top. The benchmark implements a small linear pairwise logistic model. It weights pairs by the difference in graded gains. It does not implement a neural network or position-dependent LambdaRank gradients. We hold out an applicant, preserve the fixed preference adjustments and compare first-five quality against the hand-set coefficients. This can identify an unstable parameter without retraining an embedding model.

[Joachims, Swaminathan and Schnabel](https://arxiv.org/pdf/1608.04468) explain the selection bias in learning directly from clicks and a way to account for exposure with propensity weights. That needs credible propensities. This app has explicit local feedback and no randomized position log, so it does not treat ignored results as bad jobs or estimate a causal effect from clicks.

## What this changed in the app

The [current scorer](matching.md#why-separate-retrieval-and-review) separates the requested occupation, evidence from the work itself and terms that distinguish nearby openings. The last component matters when ten openings share the same title. A normalized term like “reconciliation” from a project can distinguish a ledger job from a search backend job even if both require Go and SQL. The [same-title experiment](../evidence/2026-12-12-specialization-plan.md) led to a limited vocabulary of tasks and their inflections. An unrestricted text comparator recovered more sections belonging to the same posting. It was weaker on the judged searches with preferences. Boilerplate, shared writing style and actual technical fit can all create text overlap.

Weights are visible in [the formula](matching.md#local-points-for-one-eligible-pool) and checked against the [Rust ordering for all 625 pairs](../scripts/rank_view.py). A strong score for the wrong résumé, mixed evidence on close alternatives and the small amount of human-labeled data argue for displaying the reason and leaving the decision to the applicant.

## What to measure next

1. Retain the actual candidate pool, timestamp, profile revision, posting revision, policy version and exposure position for an opt-in local evaluation. A later extraction or changed listing must not silently change an earlier test.
2. Label a stratified sample of top-five results and close misses, including generic titles. Separate worthwhile, stretch, irrelevant and explicit blocker. Compare two blinded orders. A dismissal is useful only in context. An untouched posting is unobserved.
3. Hold out whole later weeks and employers, deduplicate reposts, and include changing preferences. Measure viable recall before the review budget, NDCG@5 after selection, first choice, conflicts, unseen employers, latency and classifier spend. For small samples report wins, losses and paired uncertainty.
4. Compare the offline encoder and pairwise experiments on human judgments before deploying either. A future model needs an explicit data-flow decision, evaluation of cold start and stale revisions, and a fallback that preserves search. The benchmark never sends résumés or postings to a provider.
