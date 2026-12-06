# Experimental chat translation

This prototype is available in private builds that explicitly enable the
`chat-translation` Cargo feature. Aurora's normal packaging does not enable
it. The experiment has no installer step, Python environment, downloaded
language pack, bundled translation model, or separate process.

## Build and try the offline demo

From the repository root, with Aurora's pinned Rust toolchain and the usual
build prerequisites:

```text
cargo run --locked -p aurora-viewer --features chat-translation -- --title "Test chat translation"
```

Set `AURORA_DEMO=1` and `AURORA_DEMO_CHAT_TRANSLATION=1` before running that
command to see a fixed synthetic translation. Replace the second value with
`manual` for the Nearby button or `private` for the private IM button.
The demo uses a fixture and makes no Azure requests.

| System | Notes |
|---|---|
| Windows x86-64 | Set variables in PowerShell with `$env:AURORA_DEMO = '1'` and `$env:AURORA_DEMO_CHAT_TRANSLATION = 'manual'`. Use the normal Windows build prerequisites. |
| Linux x86-64 | Prefix the Cargo command with `AURORA_DEMO=1 AURORA_DEMO_CHAT_TRANSLATION=manual`. Use the normal Linux build prerequisites. |
| macOS arm64 | Use the same shell syntax as Linux and the normal macOS build prerequisites. |

## What goes to Microsoft

In an experimental build, open **Preferences › Chat**, supply an Azure
Translator resource key, region when required, and a target language, then
enable translation. The client is created on the first eligible request and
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
