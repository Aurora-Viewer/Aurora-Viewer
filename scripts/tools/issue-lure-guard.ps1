# Rules of the issue lure guard (HUMANS.md "Issue lure guard",
# docs/BUG_REPORTING.md "Fake fixes in the comments"): a comment on someone
# else's issue, from an account outside the team that is a few days old at
# most, with a link to a file to download, is a malware lure passed off as a
# fix. On 2026-11-29 two accounts made minutes earlier posted a "fix.zip"
# that way on two new crash reports. A command that downloads and runs
# something, for the reader to paste (PowerShell's iex of a download, a
# download piped into a shell, mshta, an encoded PowerShell command, the
# Run box), is one whatever the account's age: on 2026-12-13 an account
# two months old told readers of a new issue to paste an "iex (irm ...)"
# whose host was put together by "-f", so that no link showed.
#
# Pure functions, no GitHub call: scripts/issue-lure-guard.ps1 applies them,
# scripts/test-issue-lure-guard.ps1 tests them. A comment is written by
# anyone: its text is only ever matched, never run, and nothing of it leaves
# these functions but the reason of a match and a host name of a fixed shape
# (never the link itself, which nothing may print or send on).
#
# The text is read against someone who knows the rule. A link is read every
# way a page or a browser may read it (as written, and with its Markdown
# escapes and HTML entities decoded), and one reading that is a download is
# enough. A text that cannot be read in the time or the size allowed counts
# as a download link: only a text made for it gets there.

# How old an account may be, in days, and still count as new.
$LureGuardAccountDays = 7
# Who is outside the team: GitHub's author_association of the comment. A
# CONTRIBUTOR has a merged pull request, and is left alone.
$LureGuardOutside = @('NONE', 'FIRST_TIMER', 'FIRST_TIME_CONTRIBUTOR')
# Marker of the guard's own warning, at its end, with the hidden comment's id.
$LureGuardMarker = 'aurora-lure-guard'
# The branch whose files only the team writes (the merge queue).
$LureGuardBranch = 'main'

# Limits of the reading: characters read of one link, links read in one
# comment, links reported, and seconds for the whole comment.
$LureMaxLink = 4000
$LureMaxCandidates = 4000
$LureMaxFound = 10
$LureMaxSeconds = 5

# The reasons of a match.
$LureReasonHost = 'file host'
$LureReasonAttachment = 'attached file'
$LureReasonShortener = 'link shortener'
$LureReasonArchive = 'archive or executable'
$LureReasonNamed = 'link named like an archive or an executable'
$LureReasonLong = 'link too long to read'
$LureReasonUnreadable = 'text too tangled to read'
# The reasons of a command to paste, which count whatever the account's age.
$LureReasonRunScript = 'command that downloads and runs a script'
$LureReasonPipe = 'download piped into a shell'
$LureReasonEncoded = 'encoded PowerShell command'
$LureReasonMshta = 'mshta command'
$LureReasonRunBox = 'command to paste in the Run box'
$LureReasonWindowsFetch = 'Windows tool told to fetch from the web'
$LureReasonCommandUnreadable = 'command text too tangled to read'
$LureCommandReasons = @($LureReasonRunScript, $LureReasonPipe, $LureReasonEncoded, $LureReasonMshta, $LureReasonRunBox, $LureReasonWindowsFetch, $LureReasonCommandUnreadable)

# File hosts: a link there is a file to download, whatever its name. A host
# matches itself and its subdomains.
$LureFileHosts = @(
    'mediafire.com', 'mega.nz', 'mega.io', 'mega.co.nz',
    'dropbox.com', 'dropboxusercontent.com', 'drive.google.com', 'drive.usercontent.google.com',
    'onedrive.live.com', '1drv.ms', 'wetransfer.com', 'we.tl',
    'gofile.io', 'pixeldrain.com', 'transfer.sh', 'file.io', 'filebin.net',
    'sendspace.com', '4shared.com', 'krakenfiles.com', 'workupload.com', '1fichier.com',
    'uploadhaven.com', 'buzzheavier.com', 'qiwi.gg', 'ufile.io', 'tmpfiles.org', 'temp.sh',
    'terabox.com', 'pcloud.link', 'files.fm', 'easyupload.io', 'anonymfile.com', 'limewire.com',
    'box.com', 'icedrive.net', 'send.cm', 'fastupload.io', 'uploadnow.io', 'codeload.github.com'
)
# Hosts of attached files, where the file's name ends the link and most are
# pictures: a link there counts unless its file is one of
# $LureHarmlessExtensions.
$LureAttachmentHosts = @('cdn.discordapp.com', 'media.discordapp.net', 'catbox.moe')
$LureHarmlessExtensions = @('png', 'jpg', 'jpeg', 'gif', 'webp', 'bmp', 'mp4', 'webm', 'mov', 'mkv', 'txt', 'log')
# Link shorteners: where the link leads cannot be read.
$LureShorteners = @(
    'bit.ly', 'tinyurl.com', 't.co', 'is.gd', 'v.gd', 'cutt.ly', 'rebrand.ly', 'shorturl.at',
    'rb.gy', 'tiny.cc', 't.ly', 'ow.ly', 'buff.ly', 's.id', 'goo.su', 'shorturl.asia'
)
# Archives, disk images, installers and what Windows, macOS or Linux runs
# on a double click or a pasted command. Not "com" (a domain ending found in
# paths) nor "js" (every other web link).
$LureExtensions = @(
    'zip', 'rar', '7z', 'cab', 'tar', 'gz', 'tgz', 'bz2', 'tbz2', 'xz', 'txz', 'zst', 'iso', 'img', 'vhd', 'vhdx',
    'exe', 'msi', 'msix', 'msixbundle', 'appx', 'appxbundle', 'scr', 'bat', 'cmd', 'pif', 'lnk', 'hta',
    'vbs', 'vbe', 'jse', 'wsf', 'wsh', 'ps1', 'jar', 'cpl', 'dll',
    'dmg', 'pkg', 'command', 'appimage', 'deb', 'rpm', 'run', 'sh', 'apk'
)
# Pages that hand out an archive with no file name in the link, as
# "host/path": a repository's source archive, a drive's direct download.
$LureDownloadPages = @(
    '^github\.com/[^/]+/[^/]+/(?:zipball|tarball|archive)(?:/|\z)',
    '^api\.github\.com/repos/[^/]+/[^/]+/(?:zipball|tarball)(?:/|\z)',
    '^docs\.google\.com/uc(?:[/?]|\z)'
)

# Every pattern has bounded repeats and runs with a time limit: the text is
# hostile, and one that would take long is cut short (Find-LureLinks).
function New-LureRegex([string]$Pattern) {
    New-Object Text.RegularExpressions.Regex($Pattern, ([Text.RegularExpressions.RegexOptions]'IgnoreCase, CultureInvariant'), ([TimeSpan]::FromSeconds(2)))
}
function Get-LureAlternation([string[]]$Values) {
    (@($Values | ForEach-Object { [regex]::Escape($_) }) -join '|')
}
$extensions = Get-LureAlternation $LureExtensions
# A listed extension that ends a name: followed by the end of the text or by
# what ends a path segment, a query value or the link itself
# ("fix.zip/file", "fix.zip?ex=1", "get?file=tool.exe&x=1", "fix.zip)"),
# not by more of a name or of a search ("notes.zip-format", "cover.img.png",
# "?q=viewer.exe+crash").
$LureExtensionRegex = New-LureRegex ("\.(?:$extensions)(?=\z|[/?#&;,)\]'`"!*:~|>\s])")
$LureHarmlessRegex = New-LureRegex ('\.(?:' + (Get-LureAlternation $LureHarmlessExtensions) + ')\z')
# A label that names a file: its last word is a file name of a listed
# extension, after three words at most ("AuroraFix.zip", "Download fix.exe";
# not "aurora-viewer.exe crashes here").
$LureFileNameRegex = New-LureRegex ("^(?:\S{1,60}\s{1,3}){0,3}[^\s/\\]{1,120}\.(?:$extensions)\z")
$LureDownloadPageRegex = New-LureRegex ($LureDownloadPages -join '|')

# Where a link starts. GitHub makes a link of a scheme that follows anything
# but a letter ("1.https://", "x=https://"), and a browser reads the host
# after any number of slashes or backslashes ("https:///host", "http:host").
$LureSchemeRegex = New-LureRegex '(?<![a-z])(?:https?|ftp):[/\\]{0,8}(?=[^ \t\r\n\x0B\x0C<])'
# A link runs to the next blank or "<": a quote, a ">" or a no-break space
# does not end it in Markdown, and what follows them changes where it leads.
$LureLinkEnd = [char[]]@(' ', "`t", "`r", "`n", [char]11, [char]12, '<')
$inLink = '[^ \t\r\n\x0B\x0C<]'
# What ends a sentence or closes the Markdown around a link.
$LureTrailing = [char[]]@(')', '.', ',', ';', ':', '!', '?', ']', '}', "'", '"', '*', '_', '~', '`', '>', '|')
# "//host/path" as the target of a Markdown link, a link definition or an
# HTML link takes the scheme of the page.
$LureRelativeRegex = New-LureRegex "(?:\]\(\s{0,10}<?|\]:\s{0,10}<?|href\s{0,10}=\s{0,10}[`"']?)(?<url>//$inLink{1,$LureMaxLink})"
# What GitHub turns into a link with no scheme: a leading "www.".
$LureWwwRegex = New-LureRegex "(?<![a-z0-9./@:_-])www\.$inLink{1,$LureMaxLink}"
# A listed host written with a path but no scheme ("mediafire.com/file/...")
# is not a link on the page, but it is one to paste: it counts. The host
# alone ("it is on my Dropbox", "dropbox.com") does not.
$LureBareHostRegex = New-LureRegex ('(?<![a-z0-9./@:_-])(?:[a-z0-9-]{1,63}\.){0,4}(?:' + (Get-LureAlternation ($LureFileHosts + $LureAttachmentHosts + $LureShorteners)) + ")/$inLink{1,$LureMaxLink}")
# Targets that may hold blanks: <...> in Markdown, a quoted href in HTML.
$LureAngleRegex = New-LureRegex "<(?<url>\s{0,10}(?:(?:https?|ftp):|//)[^<>\r\n]{1,$LureMaxLink})>"
$LureHrefRegex = New-LureRegex "href\s{0,10}=\s{0,10}(?:`"(?<url>[^`"]{1,$LureMaxLink})`"|'(?<url>[^']{1,$LureMaxLink})')"
# Labels: [label](link), [label][name] with "[name]: link" elsewhere, and
# <a href="link">label</a> (read after its href). A link named like an
# archive is a lure wherever it leads.
$LureInlineRegex = New-LureRegex "\[(?<label>[^\]\r\n]{1,200})\]\(\s{0,10}<?(?<url>$inLink{1,$LureMaxLink})"
$LureReferenceRegex = New-LureRegex '\[(?<label>[^\]\r\n]{1,200})\]\[(?<name>[^\]\r\n]{0,200})\]'
$LureDefinitionRegex = New-Object Text.RegularExpressions.Regex("^[ \t>]{0,12}\[(?<name>[^\]\r\n]{1,200})\]:[ \t]{0,10}<?(?<url>$inLink{1,$LureMaxLink})",
    ([Text.RegularExpressions.RegexOptions]'IgnoreCase, CultureInvariant, Multiline'), ([TimeSpan]::FromSeconds(2)))
$LureTagRegex = New-LureRegex '<[^>]{0,300}>'
$LureAddressRegex = New-LureRegex '^(?:https?|ftp):[/\\]*(?<authority>[^/\\?#]*)(?<rest>.*)\z'
$LureStartRegex = New-LureRegex '^(?:https?|ftp):'
$LureEscapeRegex = New-LureRegex '(?:%[0-9a-f]{2})+'
$LureIdn = New-Object Globalization.IdnMapping

# "%2E" is "." to the site that serves the link: decode before matching, as
# UTF-8, a few times for an encoding of an encoding.
$LureEscapeEvaluator = [Text.RegularExpressions.MatchEvaluator] {
    param($m)
    $hex = $m.Value.Replace('%', '')
    $bytes = New-Object byte[] ($hex.Length / 2)
    for ($b = 0; $b -lt $bytes.Length; $b++) { $bytes[$b] = [Convert]::ToByte($hex.Substring(2 * $b, 2), 16) }
    [Text.Encoding]::UTF8.GetString($bytes)
}
function ConvertFrom-LureEscapes([string]$Text) {
    foreach ($i in 1..3) {
        if ($Text.IndexOf('%') -lt 0) { break }
        $next = $LureEscapeRegex.Replace($Text, $LureEscapeEvaluator)
        if ($next -eq $Text) { break }
        $Text = $next
    }
    $Text
}

# A link as found in the text -> @{ Host; Rest } (what follows the host,
# decoded), or $null when it is not an address. The host is the one a
# browser goes to: after the last "@" of the authority
# ("https://github.com@evil.example/" leads to evil.example), without port,
# decoded, and in the ASCII form of its name (full-width letters, the dots
# of other scripts and soft hyphens are folded as a browser folds them).
function Split-LureAddress([string]$Url) {
    $m = $LureAddressRegex.Match($Url)
    if (-not $m.Success) { return $null }
    $authority = ConvertFrom-LureEscapes $m.Groups['authority'].Value
    $at = $authority.LastIndexOf('@')
    if ($at -ge 0) { $authority = $authority.Substring($at + 1) }
    $hostName = ($authority -replace ':\d*\z', '').Trim('.')
    if (-not $hostName) { return $null }
    try { $hostName = $LureIdn.GetAscii($hostName) } catch { $hostName = [string]$hostName }
    @{ Host = $hostName.Trim('.').ToLowerInvariant(); Rest = (ConvertFrom-LureEscapes $m.Groups['rest'].Value) }
}

# A host of a list, or one of its subdomains ("www.mediafire.com"; not
# "notmediafire.com").
function New-LureHostRegex([string[]]$List) {
    New-LureRegex ('(?:^|\.)(?:' + (Get-LureAlternation $List) + ')\z')
}
$LureFileHostRegex = New-LureHostRegex $LureFileHosts
$LureAttachmentHostRegex = New-LureHostRegex $LureAttachmentHosts
$LureShortenerRegex = New-LureHostRegex $LureShorteners

# The project's own pages that are no download of someone else's: its
# releases (where every real build comes from), the source archives of its
# tags, the files of its main branch, and its issues, pull requests and
# discussions (pages, whatever a search in their link names). The link
# starts with such a page, and its
# path holds nothing a browser folds into another place: no "..", no
# encoding, no backslash, plain characters only. What may trail a link in
# the text (a bracket, a quote) cannot lead it elsewhere. Not the other
# pages of the repository: a commit of any fork shows under blob/<sha>, and
# anyone attaches a file to an issue (/files/).
$LureOwnPageRegexes = @{}
$LureUnsafePathRegex = New-LureRegex '\.\.|[%\\]|[^\x21-\x7E]'
function Test-LureOwnPage([string]$Url, [string]$Repo) {
    $start = $LureOwnPageRegexes[$Repo]
    if (-not $start) {
        if ($Repo -notmatch '^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+\z') { return $false }
        $pages = "releases|issues|pull|discussions|archive/refs/tags|(?:blob|tree|raw)/$([regex]::Escape($LureGuardBranch))"
        $start = New-LureRegex ('^https://github\.com/' + [regex]::Escape($Repo) + "/(?:$pages)(?=\z|[/?#])")
        $LureOwnPageRegexes[$Repo] = $start
    }
    if (-not $start.IsMatch($Url)) { return $false }
    -not $LureUnsafePathRegex.IsMatch(($Url -split '[?#]', 2)[0])
}

# Why an address is a download: @{ Reason; Host }, with Reason '' for an
# address that is none, and $null for a text that is no address. Host is ''
# when it is not plain letters, digits, dots and hyphens.
function Get-LureAddressReason([string]$Url) {
    $address = Split-LureAddress $Url
    if (-not $address) { return $null }
    $reason = ''
    if ($LureFileHostRegex.IsMatch($address.Host)) {
        $reason = $LureReasonHost
    } elseif ($LureAttachmentHostRegex.IsMatch($address.Host)) {
        $path = ($address.Rest -split '[?#]', 2)[0]
        if (-not $LureHarmlessRegex.IsMatch($path)) { $reason = $LureReasonAttachment }
    } elseif ($LureShortenerRegex.IsMatch($address.Host)) {
        $reason = $LureReasonShortener
    }
    if (-not $reason -and $LureDownloadPageRegex.IsMatch($address.Host + $address.Rest)) { $reason = $LureReasonArchive }
    if (-not $reason -and $LureExtensionRegex.IsMatch($address.Rest)) { $reason = $LureReasonArchive }
    $shown = ''
    if ($address.Host -cmatch '^[a-z0-9.-]{1,100}\z') { $shown = $address.Host }
    [pscustomobject]@{ Reason = $reason; Host = $shown }
}

# The text of a label, without its Markdown marks, tags and entities.
function Get-LureLabelText([string]$Label) {
    if (-not $Label) { return '' }
    ([Net.WebUtility]::HtmlDecode($LureTagRegex.Replace($Label, '')) -replace '[*_`~]', '').Trim()
}

# Why a link found in the text is a download, or $null. $Label: the text of
# the link, if any. The link is read as written, and with the Markdown
# escapes ("\.") and HTML entities ("&#46;") a page decodes in a link's
# target: either reading that is a download counts, and only a link whose
# every reading is one of the project's own pages is left out.
function Get-LureLinkReason([string]$Url, [string]$Label, [string]$Repo) {
    # a browser drops the tabs and line breaks of a link
    $Url = ($Url -replace '[\t\r\n]', '').Trim()
    if ($Url.StartsWith('//')) { $Url = "https:$Url" }
    $readings = @($Url)
    if ($Url.IndexOf('\') -ge 0 -or $Url.IndexOf('&') -ge 0) {
        $decoded = [Net.WebUtility]::HtmlDecode(($Url -replace '\\([!-/:-@\[-`{-~])', '$1'))
        if ($decoded -ne $Url) { $readings += $decoded }
    }
    # most targets of Markdown links are no address at all ("#anchor", a
    # path); and a link whose every reading is one of our pages is left out
    $started = $false
    $own = $true
    foreach ($reading in $readings) {
        if ($LureStartRegex.IsMatch($reading)) { $started = $true }
        if (-not (Test-LureOwnPage $reading $Repo)) { $own = $false }
    }
    if (-not $started -or $own) { return $null }
    $address = $false
    foreach ($reading in $readings) {
        # what ends a sentence or closes the Markdown around the link
        $link = Get-LureAddressReason $reading.TrimEnd($LureTrailing)
        if (-not $link) { continue }
        if ($link.Reason) { return $link }
        $address = $true
    }
    if ($address -and $LureFileNameRegex.IsMatch((Get-LureLabelText $Label))) {
        return [pscustomobject]@{ Reason = $LureReasonNamed; Host = '' }
    }
    $null
}

# The links of a text, as @{ Url; Label; Cut } (Cut: the link goes on past
# the characters read). The same link may come out of several patterns.
function Get-LureCandidates([string]$Body) {
    $found = New-Object Collections.Generic.List[object]
    # $LureMaxCandidates at most: Find-LureLinks takes a full list for a text
    # it could not read to its end
    $full = { $found.Count -ge $LureMaxCandidates }
    # every place a scheme starts, a link nested in another included
    # ("[![badge](https://a/b)](https://host/file)", "?u=https://host/file")
    foreach ($m in $LureSchemeRegex.Matches($Body)) {
        if (& $full) { break }
        $count = [Math]::Min($LureMaxLink, $Body.Length - $m.Index)
        $end = $Body.IndexOfAny($LureLinkEnd, $m.Index, $count)
        if ($end -ge 0) { $count = $end - $m.Index }
        # past the characters read with no end in sight: the link is cut
        $found.Add(@{ Url = $Body.Substring($m.Index, $count); Label = ''; Cut = ($end -lt 0 -and $m.Index + $count -lt $Body.Length) })
    }
    foreach ($m in $LureRelativeRegex.Matches($Body)) { if (& $full) { break }; $found.Add(@{ Url = $m.Groups['url'].Value; Label = ''; Cut = $false }) }
    foreach ($m in $LureAngleRegex.Matches($Body)) { if (& $full) { break }; $found.Add(@{ Url = $m.Groups['url'].Value; Label = ''; Cut = $false }) }
    foreach ($m in $LureWwwRegex.Matches($Body)) { if (& $full) { break }; $found.Add(@{ Url = "http://$($m.Value)"; Label = ''; Cut = $false }) }
    foreach ($m in $LureBareHostRegex.Matches($Body)) { if (& $full) { break }; $found.Add(@{ Url = "https://$($m.Value)"; Label = ''; Cut = $false }) }
    # an HTML link: its target as quoted, and its label up to the closing tag
    foreach ($m in $LureHrefRegex.Matches($Body)) {
        if (& $full) { break }
        $label = ''
        $from = $m.Index + $m.Length
        $chunk = $Body.Substring($from, [Math]::Min(1200, $Body.Length - $from))
        $open = $chunk.IndexOf('>')
        $close = $chunk.IndexOf('</a', [StringComparison]::OrdinalIgnoreCase)
        if ($open -ge 0 -and $close -gt $open) { $label = $chunk.Substring($open + 1, $close - $open - 1) }
        $found.Add(@{ Url = $m.Groups['url'].Value; Label = $label; Cut = $false })
    }
    foreach ($m in $LureInlineRegex.Matches($Body)) { if (& $full) { break }; $found.Add(@{ Url = $m.Groups['url'].Value; Label = $m.Groups['label'].Value; Cut = $false }) }
    # [label][name] and [name], with "[name]: link" anywhere in the text
    $definitions = @{}
    foreach ($m in $LureDefinitionRegex.Matches($Body)) {
        if (& $full) { break }
        $name = $m.Groups['name'].Value.Trim().ToLowerInvariant()
        if (-not $definitions.ContainsKey($name)) { $definitions[$name] = $m.Groups['url'].Value }
        $found.Add(@{ Url = $m.Groups['url'].Value; Label = $m.Groups['name'].Value; Cut = $false })
    }
    if ($definitions.Count) {
        foreach ($m in $LureReferenceRegex.Matches($Body)) {
            if (& $full) { break }
            $name = $m.Groups['name'].Value.Trim().ToLowerInvariant()
            if (-not $name) { $name = $m.Groups['label'].Value.Trim().ToLowerInvariant() }
            if ($definitions.ContainsKey($name)) { $found.Add(@{ Url = $definitions[$name]; Label = $m.Groups['label'].Value; Cut = $false }) }
        }
    }
    , $found
}

# The download links of a text: one @{ Reason; Host } per reason and host,
# $LureMaxFound at most. A text that takes too long, or holds too many links
# to read them all, counts as one more ($LureReasonUnreadable).
function Find-LureLinks([string]$Body, [string]$Repo) {
    if (-not $Body) { return , @() }
    $links = @()
    $seen = @{}
    $unreadable = $false
    try {
        $watch = [Diagnostics.Stopwatch]::StartNew()
        $candidates = Get-LureCandidates $Body
        if ($candidates.Count -ge $LureMaxCandidates) { $unreadable = $true }
        foreach ($c in $candidates) {
            if ($links.Count -ge $LureMaxFound) { break }
            if ($watch.Elapsed.TotalSeconds -gt $LureMaxSeconds) { $unreadable = $true; break }
            $link = Get-LureLinkReason $c.Url $c.Label $Repo
            if (-not $link -and $c.Cut) { $link = [pscustomobject]@{ Reason = $LureReasonLong; Host = '' } }
            if (-not $link) { continue }
            $key = "$($link.Reason)|$($link.Host)"
            if ($seen[$key]) { continue }
            $seen[$key] = $true
            $links += $link
        }
    } catch {
        # a pattern's time limit (the exception comes wrapped from a method call)
        $timeout = $_.Exception -is [Text.RegularExpressions.RegexMatchTimeoutException] -or $_.Exception.InnerException -is [Text.RegularExpressions.RegexMatchTimeoutException]
        if (-not $timeout) { throw }
        $unreadable = $true
    }
    if ($unreadable) { $links += [pscustomobject]@{ Reason = $LureReasonUnreadable; Host = '' } }
    , $links
}

# --- Commands to paste. The text is read as PowerShell, cmd and a shell
# read it: HTML entities decoded, invisible characters dropped, the escapes
# of PowerShell (`) and cmd (^) dropped, the dashes PowerShell takes for "-"
# folded, and quoted pieces joined ('exa'+'mple' and i''ex are "example"
# and "iex"). A host put together another way ("{0}" and "-f", a variable)
# is not read at all: the shape of the command is enough, and no host needs
# to show.
$LureInvisibleRegex = New-LureRegex '[\u00AD\u200B-\u200F\u2060\uFEFF]'
$LureDashRegex = New-LureRegex '[\u2013\u2014\u2015]'
$LureShellEscapeRegex = New-LureRegex '[`^]'
$LureJoinRegex = New-LureRegex ('[''"]\s{0,5}\+\s{0,5}[''"]')
$LureEmptyQuotesRegex = New-LureRegex '(?:''''|"")'
# A shell's old command substitution in quotes, after eval, source or an
# option (eval "`curl ...`", sh -c "`curl ...`"), reads as "$(curl ...",
# before the backticks go; inline code quoted in prose ("`curl ...`") stays
# prose.
$LureBacktickRunRegex = New-LureRegex '(?<=(?<![\w-])(?:eval|source|-{1,2}[a-z]{1,10})\s{1,5}["'']\s{0,3})`\s{0,3}(?=(?:curl|wget)(?![\w-]))'
function ConvertTo-LureCommandText([string]$Body) {
    $text = [Net.WebUtility]::HtmlDecode($Body)
    $text = $LureInvisibleRegex.Replace($text, '')
    $text = $LureDashRegex.Replace($text, '-')
    $text = $LureBacktickRunRegex.Replace($text, '$(')
    $text = $LureShellEscapeRegex.Replace($text, '')
    $text = $LureJoinRegex.Replace($text, '')
    $LureEmptyQuotesRegex.Replace($text, '')
}
# PowerShell that runs what it downloads: a word that runs text (iex, a
# script block made of text, a command whose name is a string: & ("{1}{0}"
# -f ...)) and a download, in either order, $LureRunReach characters apart
# at most ("iex (irm ...)", "irm ... | iex",
# "iex (New-Object Net.WebClient).DownloadString(...)"), or text decoded from
# base64 ("iex ([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String(
# ...)))"). The words are found one by one and their places compared, so no
# pattern backtracks over the text; a text with more than
# $LureMaxRunWords words that run text, or $LureMaxCommandWords words in all,
# is made for it (a long log may name curl on every line; nothing names iex
# hundreds of times).
$LureRunWordRegex = New-LureRegex '(?<![\w-])(?:iex|invoke-expression)(?![\w-])|\[scriptblock\]::create|invokecommand\.(?:invokescript|newscriptblock)|&\s{0,3}\(\s{0,3}["'']'
$LureFetchWordRegex = New-LureRegex '(?<![\w-])(?:irm|iwr|invoke-restmethod|invoke-webrequest|curl|wget|start-bitstransfer)(?![\w-])|\.download(?:string|data|file)(?![\w-])|net\.webclient|frombase64string'
$LureRunReach = 420
$LureMaxRunWords = 200
$LureMaxCommandWords = 2000
# A download handed to a shell: "curl ... | sh", "wget -qO- ... | sudo bash",
# "irm ... | powershell -", "curl ... | /bin/bash", "... | cmd.exe",
# "bash -c "$(curl ...)"", "source <(curl ...)", or base64 decoded into one
# ("echo ... | base64 -d | bash"). Something to download (an address, a
# host, a variable) must stand between the downloader and the pipe, so that
# "| curl 8.5 | sh 5.2 |" in a table of versions is not one (nor a shell
# followed by a version, or by the last cell divider of its line: "| curl
# 8.5 (libcurl.so) | bash |"; a shell piped on again, "| bash | tee log",
# still runs what it reads), and an interpreter given a module or a script,
# quoted or not ("| python3 -m json.tool", '| python3 "format.py"'), does
# not run what it reads.
$lureShell = '(?:(?:sudo|doas)\s{1,5}(?:-[^\s|]{1,20}(?:\s{1,5}[^\s|-][^\s|]{0,30})?\s{1,5}){0,4})?(?:(?:[a-z]:)?(?:[/\\][\w.-]{1,40}){0,6}[/\\])?(?:(?:(?:ba|z|k|da|fi|c|tc|a)?sh|cmd|pwsh|powershell|iex|invoke-expression)|(?:python[0-9.]{0,4}|perl|ruby|node|php)(?:\.exe)?(?![\w.-])(?!\s{1,5}(?:-m(?![\w-])|["'']?[\w./\\-]{1,80}\.(?:py|pl|rb|m?js|php)(?![\w-]))))(?:\.exe)?(?![\w-]|\.\w)(?![ \t]{1,5}v?\d{1,3}\.\d|[ \t]{0,5}\|[ \t]{0,5}(?:[\r\n]|\z))'
$lureDownloader = '(?<![\w-])(?:curl|wget|irm|iwr|invoke-restmethod|invoke-webrequest)(?![\w-])'
$lureTarget = '(?:[a-z][a-z0-9+.-]{1,10}://|\$|(?<![\w.-])(?:[a-z0-9-]{1,63}\.)+[a-z]{2,24}(?![\w-])|(?<![\w.])\d{1,3}(?:\.\d{1,3}){3})'
$lureBase64 = '(?<![\w-])base64(?:\.exe)?(?:\s{1,5}-{1,2}[a-z]{1,10})*?\s{1,5}(?:-d|-D|--decode)(?![\w-])'
$LureDownloaderWordRegex = New-LureRegex ($lureDownloader + '|' + $lureBase64)
$LurePipeRegex = New-LureRegex ($lureDownloader + '(?=[^\r\n|]{0,500}?' + $lureTarget + ')[^\r\n|]{0,500}\|\s{0,5}' + $lureShell + '|(?<![\w.-])(?:' + $lureShell + '|eval|source|\.)(?:\s{1,5}-{1,2}[a-z]{1,10}){0,3}\s{1,5}["'']?(?:\$\(|<\s{0,3}\()\s{0,5}' + $lureDownloader + '|' + $lureBase64 + '[^\r\n|]{0,100}\|\s{0,5}' + $lureShell)
# PowerShell given its command in base64: -EncodedCommand or any of its
# prefixes PowerShell takes (-e, -en, -enc, -ec...), not -ExecutionPolicy.
$LureEncodedRegex = New-LureRegex '(?<![\w-])(?:powershell|pwsh)(?:\.exe)?\b[^\r\n]{0,300}?\s[-/](?:ec|e|en|enc|enco|encod|encode|encoded|encodedc|encodedco|encodedcom|encodedcomm|encodedcomma|encodedcomman|encodedcommand)\s{1,5}["'']?[a-z0-9+/]{20,}'
# mshta given a page, a script or a share to run (not "mshta.exe" named in a log).
$LureMshtaRegex = New-LureRegex '(?<![\w-])mshta(?:\.exe)?["'']?\s{1,5}["'']?(?:https?:|ftp:|vbscript:|javascript:|about:|\\\\|[^\s"'']{1,200}\.hta(?!\w))'
# A Windows tool told to fetch and run or install from the web, wherever it
# is pasted: "regsvr32 /i:https://... scrobj.dll", "msiexec /i https://...",
# "certutil -urlcache ... https://...", "bitsadmin /transfer ... https://...".
$LureWindowsFetchRegex = New-LureRegex '(?<![\w-])(?:regsvr32(?:\.exe)?(?![\w-])[^\r\n]{0,100}?[/-]i:\s{0,3}["'']?(?:https?|ftp):|msiexec(?:\.exe)?(?![\w-])[^\r\n]{0,100}?[/-](?:i|package)\s{1,5}["'']?(?:https?|ftp):|(?:certutil(?:\.exe)?(?![\w-])[^\r\n]{0,100}?[/-]urlcache|bitsadmin(?:\.exe)?(?![\w-])[^\r\n]{0,100}?[/-]transfer)(?![\w-])[^\r\n]{0,300}?(?:https?|ftp):)'
# The Run box (Win+R, or Win+X for a terminal) and something to paste or
# type in it that fetches or runs from elsewhere: a downloader, a share, or
# a Windows tool given an address to fetch (certutil -urlcache, msiexec /i
# of a page, regsvr32 /i: of a page, rundll32 of a page or a share), a
# hidden PowerShell window, or curl and wget saving or handing on what they
# fetch ("curl -v https://... and paste the output" is help). "Win+R, type
# dxdiag", "Win+R, paste %LOCALAPPDATA%\Aurora", "rundll32 sysdm.cpl,..." or
# "certutil -hashfile aurora.zip SHA256 and compare it with" a release
# page are help, not lures; a link elsewhere in the comment is not what is
# pasted. The command may come before the mention when the reader is told
# to paste it there ("Copy this: ... Then press Win+R, Ctrl+V and Enter"),
# not when told to type ("my script used curl -o ...; Win+R, type dxdiag").
$LureRunBoxRegex = New-LureRegex '(?<![a-z])(?:win(?:dows)?(?:\s{1,3}(?:logo\s{1,3})?key)?\s{0,3}(?:\+|and|&)\s{0,3}[rx](?![a-z0-9])|run\s{1,3}(?:dialog|box|window)(?![a-z]))'
$LurePasteRegex = New-LureRegex '(?<![a-z])(?:paste|type|ctrl\s{0,3}[+-]\s{0,3}v)(?![a-z0-9])'
$LurePastedRegex = New-LureRegex '(?<![a-z])(?:paste|ctrl\s{0,3}[+-]\s{0,3}v)(?![a-z0-9])'
$LureRemoteRunnerRegex = New-LureRegex '(?<![\w-])(?:mshta|bitsadmin|iex|invoke-expression|wscript|cscript|downloadstring|irm|iwr|invoke-restmethod|invoke-webrequest)(?![\w-])|(?<![\w-])(?:curl|wget)(?:\.exe)?(?![\w-])[^\r\n]{0,300}?(?:&&|[&;|>]|\s-o(?![\w-])|--output|--remote-name)|(?<![\w-])(?:powershell|pwsh)(?:\.exe)?(?![\w-])[^\r\n]{0,100}?\s[-/]w(?:indowstyle)?\s{1,5}h(?:idden)?(?![\w-])|(?<![\w-])certutil(?:\.exe)?(?![\w-])[^\r\n]{0,200}?[/-](?:urlcache|verifyctl)(?![\w-])|(?<![\w-])msiexec(?:\.exe)?(?![\w-])[^\r\n]{0,100}?[/-](?:i|package)\s{1,5}["'']?(?:https?:|ftp:|\\\\)|(?<![\w-])regsvr32(?:\.exe)?(?![\w-])[^\r\n]{0,100}?(?:[/-]i:\s{0,3}["'']?(?:https?:|ftp:|\\\\)|\s["'']?\\\\)|(?<![\w-])rundll32(?:\.exe)?(?![\w-])[^\r\n]{0,200}?(?:https?:|ftp:|javascript:|vbscript:|\\\\)|(?<![\w:\\])\\\\[a-z0-9][\w.-]{0,62}\\[\w$.-]'
# What a Run box mention reads after it, and before it when the reader is
# told to paste, and how many are read.
$LureRunBoxBefore = 300
$LureRunBoxWindow = 500
$LureMaxRunBoxes = 200
# The installer the project's own guides give to pipe into a shell
# (docs/MACOS.md: rustup's), whatever the account: the whole line is that
# command, or that command in a sentence ("Run `curl ... | sh` first, then
# cargo build.", "Follow docs/MACOS.md: `curl ... | sh`") whose words
# around it hold no other address, downloader, variable, pipe or command
# separator (a file name such as MACOS.md is not read as a host there).
$lureTrustedCommand = 'curl(?:\s{1,3}(?:--proto\s{1,3}''?=https''?|--tlsv1\.2|-sSf|-fsSL|-sSfL))*\s{1,3}https://sh\.rustup\.rs/?(?:\s{1,3}-sSf)?\s{0,3}\|\s{0,3}sh(?:\s{1,3}-s\s{1,3}--(?:\s{1,3}-y)?)?'
$LureTrustedCommandRegex = New-LureRegex ('^\s{0,8}(?:[-*>]\s{1,3})?(?:\$\s{1,3})?' + $lureTrustedCommand + '\s*$')
$LureTrustedInlineRegex = New-LureRegex ('^' + $lureTrustedCommand + '(?![\w/-])')
$LureUnsafeProseRegex = New-LureRegex ('[|&;<>$=`]|' + $lureDownloader + '|[a-z][a-z0-9+.-]{1,10}://|(?<![\w.])\d{1,3}(?:\.\d{1,3}){3}')

# The line of a text that holds a match.
function Get-LureLineAround([string]$Text, [int]$Index, [int]$Length) {
    $start = $Text.LastIndexOf([char]10, $Index) + 1
    $end = $Text.IndexOf([char]10, $Index + $Length)
    if ($end -lt 0) { $end = $Text.Length }
    $Text.Substring($start, $end - $start)
}

# Whether an error is a pattern's time limit (it comes wrapped from a method call).
function Test-LureTimeout($ErrorRecord) {
    $ErrorRecord.Exception -is [Text.RegularExpressions.RegexMatchTimeoutException] -or $ErrorRecord.Exception.InnerException -is [Text.RegularExpressions.RegexMatchTimeoutException]
}

# Whether the text runs what it downloads, in PowerShell: $true, $false, or
# 'tangled' (too many such words to compare).
function Test-LureRunScript([string]$Text) {
    $runs = New-Object System.Collections.Generic.List[int]
    foreach ($m in $LureRunWordRegex.Matches($Text)) {
        $runs.Add($m.Index)
        if ($runs.Count -gt $LureMaxRunWords) { return 'tangled' }
    }
    if ($runs.Count -eq 0) { return $false }
    $fetches = New-Object System.Collections.Generic.List[int]
    foreach ($m in $LureFetchWordRegex.Matches($Text)) {
        $fetches.Add($m.Index)
        if ($runs.Count + $fetches.Count -gt $LureMaxCommandWords) { return 'tangled' }
    }
    # both lists are in the text's order: one pass compares each word with
    # the nearest of the other kind
    $j = 0
    foreach ($r in $runs) {
        while ($j -lt $fetches.Count -and $fetches[$j] -lt $r - $LureRunReach) { $j++ }
        if ($j -lt $fetches.Count -and $fetches[$j] -le $r + $LureRunReach) { return $true }
    }
    $false
}

# Whether the command found at $Index is the guides' installer: its whole
# line, or the command alone in plain words.
function Test-LureTrustedCommand([string]$Text, [int]$Index, [int]$Length) {
    $line = Get-LureLineAround $Text $Index $Length
    if ($LureTrustedCommandRegex.IsMatch($line)) { return $true }
    $start = $Text.LastIndexOf([char]10, $Index) + 1
    $before = $Text.Substring($start, $Index - $start)
    $command = $LureTrustedInlineRegex.Match($line.Substring($before.Length))
    if (-not $command.Success) { return $false }
    $after = $line.Substring($before.Length + $command.Length)
    -not ($LureUnsafeProseRegex.IsMatch($before) -or $LureUnsafeProseRegex.IsMatch($after))
}

# Whether the text hands a download to a shell, other than the guides'
# installer: $true, $false, or 'tangled'.
function Test-LurePipe([string]$Text) {
    $words = 0
    foreach ($m in $LureDownloaderWordRegex.Matches($Text)) {
        $words++
        if ($words -gt $LureMaxCommandWords) { return 'tangled' }
    }
    if ($words -eq 0) { return $false }
    $pipes = 0
    foreach ($m in $LurePipeRegex.Matches($Text)) {
        $pipes++
        if ($pipes -gt $LureMaxFound) { return $true }
        if (-not (Test-LureTrustedCommand $Text $m.Index $m.Length)) { return $true }
    }
    $false
}

# Whether the text tells the reader to paste or type in the Run box
# something that fetches or runs from elsewhere.
function Test-LureRunBox([string]$Text) {
    $count = 0
    foreach ($m in $LureRunBoxRegex.Matches($Text)) {
        # a text made of Run box mentions is made for it
        $count++
        if ($count -gt $LureMaxRunBoxes) { return $true }
        $after = $Text.Substring($m.Index, [Math]::Min($LureRunBoxWindow, $Text.Length - $m.Index))
        $start = $m.Index
        if ($LurePastedRegex.IsMatch($after)) { $start = [Math]::Max(0, $m.Index - $LureRunBoxBefore) }
        $window = $Text.Substring($start, $m.Index - $start + $after.Length)
        if ($LurePasteRegex.IsMatch($window) -and $LureRemoteRunnerRegex.IsMatch($window)) { return $true }
    }
    $false
}

# The commands to paste of a text that download and run something: one
# @{ Reason; Host = '' } per kind. Each kind is read on its own: one that
# runs out of time, or meets a text made of its words, does not stop the
# others, and if none is found it counts as a command too tangled to read,
# which is hidden like the others (a lure padded until it cannot be read in
# time must not pass for an older account).
function Find-LureCommands([string]$Body) {
    if (-not $Body) { return , @() }
    $tangled = [pscustomobject]@{ Reason = $LureReasonCommandUnreadable; Host = '' }
    try { $text = ConvertTo-LureCommandText $Body }
    catch { if (-not (Test-LureTimeout $_)) { throw }; return , @($tangled) }
    $rules = @(
        @{ Reason = $LureReasonRunScript; Test = { Test-LureRunScript $text } },
        @{ Reason = $LureReasonPipe; Test = { Test-LurePipe $text } },
        @{ Reason = $LureReasonEncoded; Test = { $LureEncodedRegex.IsMatch($text) } },
        @{ Reason = $LureReasonMshta; Test = { $LureMshtaRegex.IsMatch($text) } },
        @{ Reason = $LureReasonRunBox; Test = { Test-LureRunBox $text } },
        @{ Reason = $LureReasonWindowsFetch; Test = { $LureWindowsFetchRegex.IsMatch($text) } }
    )
    $found = @()
    $unread = $false
    foreach ($rule in $rules) {
        $hit = $false
        try { $hit = & $rule.Test }
        catch { if (-not (Test-LureTimeout $_)) { throw }; $hit = 'tangled' }
        if ($hit -is [string]) { $unread = $true }
        elseif ($hit) { $found += [pscustomobject]@{ Reason = $rule.Reason; Host = '' } }
    }
    if ($unread -and $found.Count -eq 0) { $found += $tangled }
    , $found
}

# Whether what was found holds a command to paste.
function Test-LureCommandFound($Links) {
    foreach ($l in @($Links)) { if ($LureCommandReasons -contains $l.Reason) { return $true } }
    $false
}

# What needs no look at the account. $Comment: Body, Association (GitHub's
# author_association), Author and AuthorType (the comment's), IssueAuthor.
# Returns @{ Candidate; Why; Links; Command } (Command: a command to paste
# was found, which is a lure whatever the account's age).
#
# - An app's comment (a bot) is left alone: only an admin installs an app.
# - The team and those with a merged pull request are left alone.
# - The reporter's own comments on their report are left alone: a tester who
#   made an account to report a crash, and adds a zip of logs or a video,
#   is the most common new account with a file link. A lure on the lurer's
#   own issue reaches nobody's report.
function Get-LureCandidate($Comment, [string]$Repo) {
    $no = { param($why) @{ Candidate = $false; Why = $why; Links = @(); Command = $false } }
    if ($Comment.AuthorType -eq 'Bot') { return (& $no 'an app') }
    if ($LureGuardOutside -notcontains [string]$Comment.Association) { return (& $no 'team or contributor') }
    if ($Comment.Author -and $Comment.Author -eq $Comment.IssueAuthor) { return (& $no 'own report') }
    $commands = Find-LureCommands ([string]$Comment.Body)
    $links = Find-LureLinks ([string]$Comment.Body) $Repo
    $all = @($commands) + @($links)
    if (-not $all.Count) { return (& $no 'no download link') }
    if (Test-LureCommandFound $all) { return @{ Candidate = $true; Why = 'command to paste from outside the team'; Links = $all; Command = $true } }
    @{ Candidate = $true; Why = 'download link from outside the team'; Links = $all; Command = $false }
}

# The whole rule. $AccountCreated: when the comment's author made their
# account ($null: GitHub no longer knows the account, which then counts as
# new); $Now: when the comment is judged. Returns @{ Lure; Why; Links; Age;
# Command } (Age: a TimeSpan, $null when unknown). A command to paste that
# downloads and runs something is a lure whatever the account's age: the
# command of 2026-12-13 came from an account two months old.
function Get-LureVerdict($Comment, [string]$Repo, $AccountCreated, [datetime]$Now) {
    $c = Get-LureCandidate $Comment $Repo
    if (-not $c.Candidate) { return @{ Lure = $false; Why = $c.Why; Links = @(); Age = $null; Command = $false } }
    $age = $null
    if ($null -ne $AccountCreated) { $age = $Now.ToUniversalTime() - ([datetime]$AccountCreated).ToUniversalTime() }
    if ($c.Command) { return @{ Lure = $true; Why = 'command that downloads and runs something, whatever the account''s age'; Links = $c.Links; Age = $age; Command = $true } }
    if ($null -eq $age) { return @{ Lure = $true; Why = 'download link from an account GitHub no longer knows'; Links = $c.Links; Age = $null; Command = $false } }
    if ($age.TotalDays -ge $LureGuardAccountDays) {
        return @{ Lure = $false; Why = "account older than $LureGuardAccountDays days"; Links = $c.Links; Age = $age; Command = $false }
    }
    @{ Lure = $true; Why = "download link from an account under $LureGuardAccountDays days old"; Links = $c.Links; Age = $age; Command = $false }
}

# A time of the API (a text, or a DateTime where ConvertFrom-Json already
# read it as one) -> a UTC DateTime.
function ConvertTo-LureTime($Value) {
    if ($Value -is [datetime]) { return $Value.ToUniversalTime() }
    $styles = [Globalization.DateTimeStyles]'AssumeUniversal, AdjustToUniversal'
    [datetime]::Parse([string]$Value, [Globalization.CultureInfo]::InvariantCulture, $styles)
}

# "6 minutes", "1 hour", "3 days".
function Format-LureAge($Age) {
    if ($null -eq $Age) { return $null }
    $plural = { param([int]$n, $unit) if ($n -eq 1) { "1 $unit" } else { "$n ${unit}s" } }
    if ($Age.TotalMinutes -lt 1) { return 'less than a minute' }
    if ($Age.TotalHours -lt 1) { return (& $plural ([int][Math]::Floor($Age.TotalMinutes)) 'minute') }
    if ($Age.TotalDays -lt 1) { return (& $plural ([int][Math]::Floor($Age.TotalHours)) 'hour') }
    & $plural ([int][Math]::Floor($Age.TotalDays)) 'day'
}

# A GitHub login, or '' when the value is not one (never trust the shape of
# a value read from an event). "\z", not "$": "$" lets a final line break by.
function Get-LureLogin($Value) {
    if ([string]$Value -match '^[A-Za-z0-9](?:[A-Za-z0-9-]{0,38})\z') { return [string]$Value }
    ''
}

# The warning for the reporter, posted on the issue once the comment is
# hidden. $Reporter: the issue's author ('' to greet nobody); $Age: the
# account's age when it posted (a TimeSpan, $null when unknown); $Hidden:
# $false when the comment could not be hidden; $Command: the comment gave a
# command to paste rather than a file.
function Format-LureWarning([string]$Reporter, $Age, [string]$Repo, [long]$CommentId, [bool]$Hidden = $true, [bool]$Command = $false) {
    $account = 'an account that GitHub no longer knows'
    $ageText = Format-LureAge $Age
    if ($ageText) { $account = "an account created $ageText before it posted" }
    elseif ($Command) { $account = 'an account outside the team' }
    $done = 'It has been hidden as spam, automatically.'
    if (-not $Hidden) { $done = 'Do not open it; a maintainer will hide it.' }
    $hello = ''
    if ($Reporter) { $hello = "@$Reporter, a" } else { $hello = 'A' }
    $releases = "[release page of this repository](https://github.com/$Repo/releases)"
    $body = @(
        '## Do not run the file offered in the comments',
        '',
        "$hello comment on this report offered a file to download, from $account. $done This is how malware is passed off as a ""fix"" or a ""diagnostic tool"" on crash reports.",
        '',
        "**The Aurora team never hands out a fix or a tool as a download.** A test build only ever comes from a $releases, named on the issue by a team member (the ""Member"" badge beside their name), never from a file-sharing site, a chat attachment or a link from an account you do not know.",
        '',
        'If you downloaded the file, delete it. If you opened or ran anything from it, run a full scan with your antivirus and change the passwords saved on that PC.'
    )
    if ($Command) {
        if (-not $Hidden) { $done = 'Do not run it; a maintainer will hide it.' }
        $body = @(
            '## Do not run the command offered in the comments',
            '',
            "$hello comment on this report gave a command to paste that downloads and runs a program, from $account. $done This is how malware is passed off as a ""fix"" on crash reports.",
            '',
            "**The Aurora team never asks you to download and run anything.** A team member (the ""Member"" badge beside their name) may ask you to start the viewer with a setting, for one launch; a test build only ever comes from a $releases.",
            '',
            'If you ran the command, run a full scan with your antivirus and change the passwords saved on that PC.'
        )
    }
    (@($body) + @(
        '',
        'When in doubt, ask here before running anything. Your report is still being looked at.',
        '',
        '<sub>Posted by the Issue lure guard workflow. If the hidden comment was genuine, a maintainer will show it again.</sub>',
        '',
        "<!-- $LureGuardMarker comment=$CommentId -->"
    )) -join "`n"
}

# Whether one of an issue's comments is the guard's warning for this comment
# (its marker): the guard acts once per comment, so a comment a maintainer
# showed again is not hidden again when its author edits it. $Bodies: the
# texts of the comments github-actions wrote on the issue.
function Test-LureHandled([string[]]$Bodies, [long]$CommentId) {
    $marker = "<!-- $LureGuardMarker comment=$CommentId -->"
    foreach ($b in $Bodies) { if ($b -and $b.Contains($marker)) { return $true } }
    $false
}

# What the alert of a lure starts with: Discord then notifies everyone who
# is online in the channel. The test of the alert pings nobody.
$LureGuardPing = '@here'

# Whether a message may ping: it starts with $LureGuardPing and holds no
# other "@". Discord is then allowed that one mention; for any other text it
# is allowed none, so that nothing that got into a message can ping anyone.
function Test-LurePing([string]$Text) {
    $Text.StartsWith("$LureGuardPing ") -and $Text.IndexOf('@', 1) -lt 0
}

# The message for the team's Discord channel, under the 2,000 characters
# Discord takes. Nothing of the comment's text goes in it: the link to the
# comment on GitHub, built here, the login and the hosts, both of a fixed
# shape (neither can hold an "@") and written as code so that Discord makes
# no link of them. $Hidden, $Warned: what the guard managed to do.
function Format-LureAlert([string]$Repo, [int]$Issue, [long]$CommentId, [string]$Login, $Age, $Links, [bool]$Hidden, [bool]$Warned) {
    $who = 'an account GitHub no longer knows'
    $safeLogin = Get-LureLogin $Login
    $ageText = Format-LureAge $Age
    if ($safeLogin -and $ageText) { $who = "``$safeLogin`` (account created $ageText before)" }
    elseif ($safeLogin) { $who = "``$safeLogin`` (account age unknown)" }
    $all = @($Links | ForEach-Object {
            if ($_.Host -match '^[a-z0-9.-]{1,100}\z') { "$($_.Reason) ``$($_.Host)``" } else { $_.Reason }
        } | Select-Object -Unique)
    $what = @($all | Select-Object -First 5) -join ', '
    if ($all.Count -gt 5) { $what += " and $($all.Count - 5) more" }
    $state = 'Hidden as spam, reporter warned.'
    if (-not $Hidden -and -not $Warned) { $state = '**It could NOT be hidden and the reporter was NOT warned: do both by hand.**' }
    elseif (-not $Hidden) { $state = '**It could NOT be hidden: hide it by hand (the comment''s menu, Hide, Spam).** The reporter was warned.' }
    elseif (-not $Warned) { $state = 'Hidden as spam, but **the reporter could NOT be warned: post the warning by hand.**' }
    $text = @(
        "$LureGuardPing **Malware lure on issue #$Issue** ($Repo)",
        "From $who. Found: $what.",
        $state,
        'To do: check it, and block the account for the organisation if it is a lure (an admin''s decision). If the comment was genuine, show it again (its menu, Unhide).',
        "<https://github.com/$Repo/issues/$Issue#issuecomment-$CommentId>",
        '**Do not open the link of the hidden comment, nor run its command.**'
    ) -join "`n"
    if ($text.Length -gt 1900) { $text = $text.Substring(0, 1900) }
    $text
}

# The message of a test of the alert, run by hand from the workflow.
function Format-LureTestAlert([string]$Repo) {
    $where = ''
    if ($Repo -match '^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+\z') { $where = " ($Repo)" }
    @(
        "**Test of the Issue lure guard alert**$where",
        'Nothing happened: a maintainer ran the workflow by hand to check that its alerts reach this channel.'
    ) -join "`n"
}

# A Discord webhook address, and nothing else: the secret is never sent to
# another host, whatever it was set to. Returns $true or $false.
function Test-LureWebhook([string]$Url) {
    $Url -match '^https://(?:(?:canary|ptb)\.)?discord(?:app)?\.com/api/(?:v\d{1,2}/)?webhooks/\d{5,25}/[A-Za-z0-9_-]{20,200}(?:\?thread_id=\d{5,25})?\z'
}
