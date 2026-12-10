# DBByte file-type probe for STClient (Windows PowerShell 5.1+ / PowerShell 7).
# Uses curl.exe (included with Windows 10/11). Never prints your API key.
#
#   $env:DBBYTE_API_KEY = "dbk_..."      # needs Write + Delete permission
#   .\dbbyte-probe.ps1
#
# Optional: $env:DBBYTE_BUCKET (default stclient), $env:DBBYTE_BASE_URL (default https://api.dbbyte.com)
# $env:DRY_RUN = "1"  -> builds the test files and prints the requests, sends nothing.
$ErrorActionPreference = "Stop"
$Base   = if ($env:DBBYTE_BASE_URL) { $env:DBBYTE_BASE_URL } else { "https://api.dbbyte.com" }
$Bucket = if ($env:DBBYTE_BUCKET) { $env:DBBYTE_BUCKET } else { "stclient" }
$Dry    = $env:DRY_RUN -eq "1"
if (-not $Dry -and -not $env:DBBYTE_API_KEY) { Write-Host "Set `$env:DBBYTE_API_KEY first."; exit 2 }
if (-not (Get-Command curl.exe -ErrorAction SilentlyContinue)) { Write-Host "curl.exe is required (Windows 10/11 includes it)."; exit 2 }

$Tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("stclient-probe-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $Tmp | Out-Null
$Ts = [int][double]::Parse((Get-Date -UFormat %s))

function New-Archive($Out, $Kind) {
  Add-Type -AssemblyName System.IO.Compression
  Add-Type -AssemblyName System.IO.Compression.FileSystem
  if (Test-Path $Out) { Remove-Item $Out }
  $zip = [System.IO.Compression.ZipFile]::Open($Out, "Create")
  try {
    if ($Kind -eq "jar") {
      $e = $zip.CreateEntry("META-INF/MANIFEST.MF")
      $w = New-Object System.IO.StreamWriter($e.Open()); $w.Write("Manifest-Version: 1.0`r`n`r`n"); $w.Dispose()
    } else {
      $e = $zip.CreateEntry("hello.txt")
      $w = New-Object System.IO.StreamWriter($e.Open()); $w.Write("hello from the STClient probe`n"); $w.Dispose()
    }
  } finally { $zip.Dispose() }
}
Set-Content -Path (Join-Path $Tmp "probe.txt") -Value "STClient probe text file" -Encoding ASCII
New-Archive (Join-Path $Tmp "probe.zip") "zip"
New-Archive (Join-Path $Tmp "probe.jar") "jar"
foreach ($f in "probe.zip", "probe.jar") {
  $b = [System.IO.File]::ReadAllBytes((Join-Path $Tmp $f))
  Write-Host ("built {0,-10} {1,5} bytes, magic: {2}" -f $f, $b.Length, (($b[0..3] | ForEach-Object { $_.ToString("X2") }) -join " "))
}

$Cases = @(
  @("control: .txt as text/plain", "probe.txt", "text/plain"),
  @(".zip as application/zip", "probe.zip", "application/zip"),
  @(".zip as application/x-zip-compressed", "probe.zip", "application/x-zip-compressed"),
  @(".zip as application/octet-stream", "probe.zip", "application/octet-stream"),
  @(".jar as application/java-archive", "probe.jar", "application/java-archive"),
  @(".jar as application/octet-stream", "probe.jar", "application/octet-stream")
)
$Accepted = @(); $Results = @(); $n = 0
foreach ($c in $Cases) {
  $label, $file, $mime = $c; $n++
  $key = "stclient-probe-$Ts-$n-$file"
  if ($Dry) { Write-Host "[dry] POST $Base/storage/$Bucket/upload  -F file=@$file;filename=$key;type=$mime   (Authorization: Bearer ****)"; continue }
  $resp = Join-Path $Tmp "resp.txt"
  $code = & curl.exe -sS -m 60 -o $resp -w "%{http_code}" -X POST -H "Authorization: Bearer $($env:DBBYTE_API_KEY)" `
          -F "file=@$(Join-Path $Tmp $file);filename=$key;type=$mime" "$Base/storage/$Bucket/upload" 2>$null
  if (-not $code) { $code = "000" }
  $body = if (Test-Path $resp) { (Get-Content $resp -Raw -ErrorAction SilentlyContinue) } else { "" }
  if ($body -and $body.Length -gt 300) { $body = $body.Substring(0, 300) }
  $ok = $code -match "^2"
  if ($ok) { $Accepted += $key }
  $verdict = if ($ok) { "ACCEPTED" } else { "REJECTED" }
  $Results += [pscustomobject]@{ Verdict = $verdict; Label = $label; Code = $code }
  Write-Host ("{0,-9} HTTP {1,-3} {2}`n          {3}" -f $verdict, $code, $label, ($body -replace "[\r\n]+", " "))
}

if (-not $Dry) {
  Write-Host "`n== signed upload link requests (no file is uploaded) =="
  foreach ($pair in @(@("probe.jar", "application/java-archive"), @("probe.zip", "application/zip"))) {
    $file, $mime = $pair
    $size = (Get-Item (Join-Path $Tmp $file)).Length
    $json = '{"name":"stclient-probe-' + $Ts + '-url-' + $file + '","contentType":"' + $mime + '","size":' + $size + '}'
    $jf = Join-Path $Tmp "req.json"; [System.IO.File]::WriteAllText($jf, $json)
    $resp = Join-Path $Tmp "resp2.txt"
    $code = & curl.exe -sS -m 30 -o $resp -w "%{http_code}" -X POST -H "Authorization: Bearer $($env:DBBYTE_API_KEY)" `
            -H "Content-Type: application/json" --data-binary "@$jf" "$Base/storage/$Bucket/upload-url" 2>$null
    $body = (Get-Content $resp -Raw -ErrorAction SilentlyContinue) -replace '"url"\s*:\s*"[^"]*"', '"url":"<redacted>"'
    if ($body.Length -gt 300) { $body = $body.Substring(0, 300) }
    Write-Host ("HTTP {0,-3} {1} ({2})`n          {3}" -f $code, $file, $mime, ($body -replace "[\r\n]+", " "))
  }

  if ($Accepted.Count -gt 0) {
    Write-Host "`n== cleanup =="
    foreach ($key in $Accepted) {
      $code = & curl.exe -sS -m 30 -o NUL -w "%{http_code}" -X DELETE -H "Authorization: Bearer $($env:DBBYTE_API_KEY)" "$Base/storage/$Bucket/delete/$key" 2>$null
      Write-Host "delete $key -> HTTP $code"
    }
    Write-Host "(If versioning is on, old versions may remain; check the DBByte dashboard.)"
  }

  $ctrl = [bool]($Results | Where-Object { $_.Verdict -eq "ACCEPTED" -and $_.Label -like "control*" })
  $zipok = [bool]($Results | Where-Object { $_.Verdict -eq "ACCEPTED" -and $_.Label -like ".zip*" })
  $jarok = [bool]($Results | Where-Object { $_.Verdict -eq "ACCEPTED" -and $_.Label -like ".jar*" })
  Write-Host "`n== summary =="
  Write-Host "control .txt accepted: $ctrl   .zip accepted: $zipok   .jar accepted: $jarok"
  if (-not $ctrl) { Write-Host "!! Even the plain-text control failed: check the API key, its Write permission, the bucket name '$Bucket' and the base URL before judging jar/zip." }
}
Remove-Item -Recurse -Force $Tmp -ErrorAction SilentlyContinue
