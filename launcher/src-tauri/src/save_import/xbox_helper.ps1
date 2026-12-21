# FANTAA's Xbox cloud reader, adapted from GTA 6 Save to Anything by Noamb15 (MIT).
#
# The launcher starts this inside the Xbox app's package, as the player, so the Xbox app's own sign-in can
# authorize each request. No password or token leaves this process or is written to disk. It can only send
# GET requests, for the player's Gamertag and for this title's cloud saves of the same account.
# It answers one JSON line per request over a pipe that only this Windows user can open.
param([Parameter(Mandatory = $true)][ValidatePattern('^FANTAA-Xbox-[0-9a-f]{32}$')][string]$PipeName)

$ErrorActionPreference = 'Stop'
$ProfileUrl = 'https://profile.xboxlive.com/users/me/profile/settings?settings=Gamertag'
$pipe = $null; $http = $null; $manager = $null

function Get-Root($err) {
    $e = $err.Exception
    while ($null -ne $e.InnerException) { $e = $e.InnerException }
    # Never pass on an address or anything that looks like a token.
    $text = [regex]::Replace([string]$e.Message, 'https?://\S+|eyJ[A-Za-z0-9_.-]+|[A-Za-z0-9_+/=-]{40,}', '[hidden]')
    $text = '{0} 0x{1:X8}: {2}' -f $e.GetType().Name, ($e.HResult -band 0xffffffffL), $text
    return $text.Substring(0, [Math]::Min(300, $text.Length))
}

try {
    $security = New-Object System.IO.Pipes.PipeSecurity
    $me = [System.Security.Principal.WindowsIdentity]::GetCurrent().User
    $security.SetAccessRuleProtection($true, $false)
    $security.AddAccessRule((New-Object System.IO.Pipes.PipeAccessRule($me, [System.IO.Pipes.PipeAccessRights]::FullControl, [System.Security.AccessControl.AccessControlType]::Allow)))
    $pipe = New-Object System.IO.Pipes.NamedPipeServerStream($PipeName, [System.IO.Pipes.PipeDirection]::InOut, 1,
        [System.IO.Pipes.PipeTransmissionMode]::Byte, [System.IO.Pipes.PipeOptions]::Asynchronous, 65536, 65536, $security)
    if (-not $pipe.WaitForConnectionAsync().Wait(60000)) { exit 2 }
    $utf8 = New-Object System.Text.UTF8Encoding($false)
    $reader = New-Object System.IO.StreamReader($pipe, $utf8, $false, 65536, $true)
    $writer = New-Object System.IO.StreamWriter($pipe, $utf8, 65536, $true)
    $writer.AutoFlush = $true
    function Send-Line($obj) { $writer.WriteLine(($obj | ConvertTo-Json -Depth 4 -Compress)) }

    $reason = 'xbox_app'
    try {
        Add-Type -AssemblyName System.Runtime.WindowsRuntime
        Add-Type -AssemblyName System.Net.Http
        $ns = 'Microsoft.GamePlatform.Services.Identity.'
        $tail = ', Microsoft.GamePlatform.Services, ContentType=WindowsRuntime'
        $userType = [Type]::GetType($ns + 'User' + $tail, $true)
        $requestType = [Type]::GetType($ns + 'TokenRequest' + $tail, $true)
        $resultType = [Type]::GetType($ns + 'TokenRequestResult' + $tail, $true)
        $asTask = [System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
            $_.Name -eq 'AsTask' -and $_.IsGenericMethod -and $_.GetParameters().Count -eq 1 } | Select-Object -First 1
        function Wait-Op($op, $type) {
            $task = $asTask.MakeGenericMethod($type).Invoke($null, @($op))
            if (-not $task.Wait(30000)) { throw 'The Xbox app took too long to answer' }
            return $task.Result
        }
        # The Xbox app's own client and title.
        $init = [Activator]::CreateInstance([Type]::GetType($ns + 'XboxAuthInitializationArgs' + $tail, $true), [object[]]@('000000004424da1f', [uint32]704208617))
        $manager = [Activator]::CreateInstance([Type]::GetType($ns + 'XboxAuthManager' + $tail, $true), [object[]]@($init))
        $reason = 'not_signed_in'
        $user = Wait-Op ($manager.TryAddDefaultUserSilentlyAsync()) $userType
        $xuid = [string]$user.XuidStr
        if ($xuid -notmatch '^[0-9]{1,20}$') { throw 'not signed in' }
        $reason = 'xbox_live'
        $storage = 'https://titlestorage.xboxlive.com/connectedstorage/users/xuid(' + $xuid + ')/scids/00000000-0000-0000-0000-00007952987a'
        $handler = New-Object System.Net.Http.HttpClientHandler
        $handler.AllowAutoRedirect = $false
        $handler.UseCookies = $false
        $http = New-Object System.Net.Http.HttpClient($handler)
        $http.Timeout = [TimeSpan]::FromSeconds(60)

        function Get-Signed([string]$url, $headers, [bool]$refresh) {
            $msg = New-Object System.Net.Http.HttpRequestMessage([System.Net.Http.HttpMethod]::Get, $url)
            try {
                foreach ($n in $headers.Keys) { $null = $msg.Headers.TryAddWithoutValidation($n, [string]$headers[$n]) }
                $req = [Activator]::CreateInstance($requestType, [object[]]@('GET', $url))
                $req.IgnoreTitleIdentity = $true
                if ($refresh) {
                    $force = $requestType.GetProperty('ForceRefresh')
                    if ($null -ne $force -and $force.CanWrite) { $force.SetValue($req, $true, $null) }
                }
                $cred = Wait-Op ($user.GetTokenAndSignatureAsync($req)) $resultType
                $null = $msg.Headers.TryAddWithoutValidation('Authorization', [string]$cred.Token)
                if ($cred.Signature) { $null = $msg.Headers.TryAddWithoutValidation('Signature', [string]$cred.Signature) }
                $resp = $http.SendAsync($msg).GetAwaiter().GetResult()
                try {
                    return @{ status = [int]$resp.StatusCode; body = [Convert]::ToBase64String($resp.Content.ReadAsByteArrayAsync().GetAwaiter().GetResult()) }
                } finally { $resp.Dispose() }
            } finally { $msg.Dispose() }
        }

        $about = @{ 'x-xbl-contract-version' = '2'; 'Accept' = 'application/json' }
        $r = Get-Signed $ProfileUrl $about $false
        if ($r.status -in 401, 403) { $r = Get-Signed $ProfileUrl $about $true }
        if ($r.status -ne 200) { throw ('Xbox Live answered ' + $r.status) }
        $profile = [System.Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($r.body)) | ConvertFrom-Json
        if ([string]$profile.profileUsers[0].id -ne $xuid) { throw 'Xbox Live named another account' }
        $tag = [string]($profile.profileUsers[0].settings | Where-Object { $_.id -eq 'Gamertag' } | Select-Object -First 1).value
    } catch {
        Send-Line @{ ok = $false; reason = $reason; detail = (Get-Root $_) }
        exit 3
    }
    Send-Line @{ ok = $true; gamertag = $tag }

    $save = @{
        'x-xbl-contract-version' = '107'; 'Accept' = 'application/json, */*'; 'Accept-Language' = 'en-US'
        'x-xbl-pfn' = 'RockstarGamesInc.28872443D20A7_k2ss7vbb13xte'; 'Accept-Encoding' = 'identity'
    }
    while ($null -ne ($line = $reader.ReadLine())) {
        try {
            $q = $line | ConvertFrom-Json
            $path = [string]$q.path
            # Only a list page or one item directly below this title's own storage.
            if ($path -notmatch '\A(\?[A-Za-z0-9._~%=&-]+|/[A-Za-z0-9,._~%-]+)\z' -or $path -match '\.\.|(?i:%2e|%5c|%00)|^/.*%2f') { throw 'refused address' }
            $reply = Get-Signed ($storage + $path) $save ($q.refresh -eq $true)
        } catch { $reply = @{ error = (Get-Root $_) } }
        Send-Line $reply
    }
} catch {
    exit 1
} finally {
    if ($null -ne $http) { $http.Dispose() }
    if ($null -ne $manager) { try { $manager.Dispose() } catch {} }
    if ($null -ne $pipe) { $pipe.Dispose() }
}
