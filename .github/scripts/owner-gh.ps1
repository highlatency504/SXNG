$repositoryOwner = 'highlatency504'
$credentialRequest = @('protocol=https', 'host=github.com', "username=$repositoryOwner", '')
$environment = [EnvironmentVariableTarget]::Process
$previousToken = [Environment]::GetEnvironmentVariable('GH_TOKEN', $environment)
$previousPrompt = [Environment]::GetEnvironmentVariable('GIT_TERMINAL_PROMPT', $environment)
$previousInteraction = [Environment]::GetEnvironmentVariable('GCM_INTERACTIVE', $environment)
$arguments = @($args | ForEach-Object { if ($_ -is [array]) { $_ -join ',' } else { $_ } })

try {
    $env:GIT_TERMINAL_PROMPT = '0'
    $env:GCM_INTERACTIVE = 'Never'
    $record = $credentialRequest | git credential fill
    if ($LASTEXITCODE -ne 0) { throw 'Git Credential Manager no pudo obtener la credencial del proyecto.' }
    $password = $record | Where-Object { $_.StartsWith('password=') } | Select-Object -First 1
    if (-not $password) { throw 'Falta la credencial de highlatency504 en Git Credential Manager.' }

    $env:GH_TOKEN = $password.Substring(9)
    $login = gh api user --jq .login
    if ($LASTEXITCODE -ne 0 -or $login -ne $repositoryOwner) {
        throw 'GitHub no autenticó la cuenta highlatency504.'
    }
    & gh @arguments
    exit $LASTEXITCODE
} finally {
    [Environment]::SetEnvironmentVariable('GH_TOKEN', $previousToken, $environment)
    [Environment]::SetEnvironmentVariable('GIT_TERMINAL_PROMPT', $previousPrompt, $environment)
    [Environment]::SetEnvironmentVariable('GCM_INTERACTIVE', $previousInteraction, $environment)
}
