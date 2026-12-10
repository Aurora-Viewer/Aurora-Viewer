# Experimental chat translation

This prototype is available in private builds that explicitly enable the
`chat-translation` Cargo feature. Aurora's normal packaging does not enable
it. The experiment has no installer step, Python environment, downloaded
language pack, bundled translation model, or separate process.

## Reference viewers and release scope

The [Second Life 6.6.13 release notes](https://releasenotes.secondlife.com/viewer/6.6.13.580419.html)
introduced Azure and DeepL in Preferences › Chat › Translation. The current
26.5 Default release still has both providers in its
[translation client](https://github.com/secondlife/viewer/blob/Second_Life_Release%23c74c2c9b-26.5/indra/newview/lltranslate.cpp#L535),
and starts with [incoming translation off](https://github.com/secondlife/viewer/blob/Second_Life_Release%23c74c2c9b-26.5/indra/newview/app_settings/settings.xml#L12341-L12350).
With that setting enabled, its [Nearby Chat handler](https://github.com/secondlife/viewer/blob/Second_Life_Release%23c74c2c9b-26.5/indra/newview/llviewermessage.cpp#L2577-L2589)
sends text to the selected provider. The checked
[Firestorm revision](https://github.com/FirestormViewer/phoenix-firestorm/blob/72e1967402c53d7af59af52ee3e0aab0c9d28145/indra/newview/llviewermessage.cpp#L3417-L3432)
and [Alchemy Quantum release](https://github.com/AlchemyViewer/Alchemy/blob/Alchemy_Project%23666ef7bf-Quantum/indra/newview/llviewermessage.cpp#L2925-L2937)
also have opt-in Nearby Chat translation.

The Azure request follows the Second Life viewer. The default-off Nearby
option follows the reference viewers. This experiment also offers per-line
controls so readers can choose which line to send. One-to-one IM is a
separate scope decision for Aurora and requires independent review.
For an upstream proposal, review manual Nearby translation first and agree
on privacy and release scope before extending IM coverage.

## Try DeepL without a card

In the experimental build, open **Preferences › Chat › Nearby chat** and
enable chat translation to unlock setup. DeepL is selected for new settings.
Paste your DeepL key and click the translation icon under an eligible live
Nearby message. Your own live Nearby messages can be translated by clicking
their icon, which makes it possible to try with a synthetic line and one
account. DeepL only offers manual Nearby translation.
Switching providers preserves the main switch and turns automatic Nearby off.
Turning the main switch off hides translation controls from the chat UI.
The Nearby composer's translation menu also offers DeepL and Azure directly.
Use Preferences for keys and setup. Switching to an unconfigured provider
leaves its menu available so you can open settings or switch back.
Leave the target language blank to follow the viewer language, or enter a
provider language code to override it. Each provider has its own key, and
the settings apply as you type or paste. DeepL's key is held in memory for this run
and must be entered again after restarting. Neither key is included in
settings backups. DeepL's API terms prohibit using the Developer plan
to process personal data. Use it only on non-personal text that you are
allowed to share. The translation menu shows the plan limits and links to
DeepL's actual account usage. Its session count covers only successful
requests made in this session.

The menu reads DeepL's `GET /v2/usage` after setup and refreshes it every
two minutes while translation is enabled. The request authenticates to the
same DeepL host as translation and contains no chat text. DeepL's reported
totals can lag by a few minutes. The menu shows account usage and any
configured key limit. At 60% the quota marker turns amber, at 85% it turns
red, and quota exhaustion points to the account and plan options.

Azure shows the local viewer session count and links to Azure for resource
usage. The Translate resource key is used for text translation. Azure
Monitor account totals require separate Azure management access.

DeepL's Developer plan advertises card-free signup and gives one million
characters in total. That allowance does not reset. Existing legacy API
Free keys ending in `:fx` use DeepL's Free endpoint. Azure Translator F0
offers a recurring monthly allowance. Microsoft's standard Azure signup
requires card verification.

[DeepL Developer signup](https://www.deepl.com/en/developers) ·
[DeepL API plans](https://support.deepl.com/hc/en-us/articles/360021200939-DeepL-API-plans) ·
[DeepL API terms, section 8.3](https://www.deepl.com/en/pro-license) ·
[Azure signup](https://azure.microsoft.com/en-us/pricing/purchase-options/azure-account)

[Aurora's DLSS compiler/updater](https://github.com/Aurora-Viewer/Aurora-Viewer/pull/6013)
automates a private Windows build with the DLSS feature enabled. Aurora also
has a separate path for users to acquire the NVIDIA components and accept
their terms. A private build of this translation experiment can use the same
idea of an optional build feature. Moving the HTTP call to a helper process
would still send message text to the provider and need a decision under
[Aurora's AI policy](https://aurora-viewer.org/ai-policy/). Independent
offline translation is available below.

## Build and try the offline demo

From the repository root, with Aurora's pinned Rust toolchain and the usual
build prerequisites:

```text
cargo run --locked -p aurora-viewer --features chat-translation -- --title "Test chat translation"
```

Set `AURORA_DEMO=1` and run a scenario below. Demo messages and translations
are fixtures. The translation client makes zero provider requests in demo
mode.

| `AURORA_DEMO_CHAT_TRANSLATION` | What to verify |
|---|---|
| `1` | The Azure Nearby demo displays the Spanish fixture and its English translation. |
| `manual` | Click the Azure action beside the Spanish line. The fixed translation appears and the original stays visible. |
| `deepl` | The DeepL Nearby demo shows both texts. |
| `deepl-manual` | The Nearby action is offered before the fixed translation appears. For the DeepL setup page, also set `AURORA_DEMO_OPTIONS=chat:translation`. Expect an empty key field, translation off, and the notice about personal data. |
| `deepl-own` | Click the translation action under your own simulated Spanish Nearby line. The original stays visible and the fixed English result appears below it. |
| `deepl-usage-60` or `azure-usage-85` | Open the translation menu to inspect synthetic quota totals. A percentage from 0 through 100 is supported. The fixture makes no provider request. |
| `private` or `private-result` | Inspect the existing Azure private IM fixture before or after translation. |

Unset `AURORA_DEMO_OPTIONS` when testing the conversation view.

| System | Notes |
|---|---|
| Windows x86-64 | Set variables in PowerShell with `$env:AURORA_DEMO = '1'` and `$env:AURORA_DEMO_CHAT_TRANSLATION = 'manual'`. Use the normal Windows build prerequisites. |
| Linux x86-64 | Prefix the Cargo command with `AURORA_DEMO=1 AURORA_DEMO_CHAT_TRANSLATION=manual`. Use the normal Linux build prerequisites. |
| macOS arm64 | Use the same shell syntax as Linux and the normal macOS build prerequisites. |

## Azure setup and data flow

In an experimental build, enable chat translation in **Preferences › Chat › Nearby chat**,
select **Azure**, and enter an Azure Translator key and any required region. The client is created on the first eligible request and
released when disabled. A per-message click works for Nearby and supported
one-to-one IM. Automatic translation is a separate option for newly received,
eligible Nearby lines. Both switches start off. Use cloud translation only
for text you have permission to share.

The viewer sends eligible message text, the target language and the resource
authentication fields to Azure over HTTPS, using Aurora's configured proxy
rule. The service is operated by
Microsoft under its own terms and usage limits. The session character count
is a local estimate for successful responses. Check the Azure portal for
resource-wide usage. The key is stored as plain text in local viewer settings
and excluded from viewer-generated settings backups. The viewer keeps the
translation results in memory. The existing history options still control
storage of the original messages.

If the Azure endpoint cannot be reached, check the network, HTTPS
connectivity and any applicable firewall or proxy configuration. Verify the
resource region and key for authorization errors, and check Azure for price
tiers or throttling. The original message remains available if a request
fails.

[Azure setup](https://learn.microsoft.com/azure/ai-services/translator/how-to/create-translator-resource) ·
[Azure service terms](https://www.microsoft.com/licensing/terms/productoffering/MicrosoftAzure) ·
[Azure data handling](https://learn.microsoft.com/legal/cognitive-services/translator/data-privacy-security) ·
[Azure service limits](https://learn.microsoft.com/azure/ai-services/translator/service-limits)

## Licence notices and an independent offline option

Whatlang, an MIT-licensed Rust crate, recognizes likely source languages
locally. The existing [third-party licence generator](../scripts/third-party-licenses.ps1)
includes it in [THIRD-PARTY-LICENSES.md](../THIRD-PARTY-LICENSES.md), which is
embedded in **Help › About › Libraries**. [NOTICE.md](../NOTICE.md) records
the reference implementation and the relationship to the Microsoft service.
Microsoft operates the service independently of Aurora.

For no-account offline translation, open `about:translations` in a
compatible desktop Firefox and paste only the text you want to translate.
The language pack is downloaded on first use and stored by Firefox.
Firefox is installed and opened independently. Aurora does not launch it,
send it messages, bundle its packs, or accept terms on the user's behalf.
[Firefox translation help](https://support.mozilla.org/en-US/kb/website-translation)
