$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$modelRoot = Join-Path $env:LOCALAPPDATA 'nyxie\voice-models'
New-Item -ItemType Directory -Path $modelRoot -Force | Out-Null

$archives = @(
    @{
        Name = 'sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01'
        Url = 'https://github.com/k2-fsa/sherpa-onnx/releases/download/kws-models/sherpa-onnx-kws-zipformer-gigaspeech-3.3M-2024-01-01.tar.bz2'
        Marker = 'encoder-epoch-12-avg-2-chunk-16-left-64.int8.onnx'
    },
    @{
        Name = 'sherpa-onnx-moonshine-base-en-quantized-2026-02-27'
        Url = 'https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-moonshine-base-en-quantized-2026-02-27.tar.bz2'
        Marker = 'encoder_model.ort'
    },
    @{
        Name = 'sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-560ms-int8-2026-06-11'
        Url = 'https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-nemotron-3.5-asr-streaming-0.6b-560ms-int8-2026-06-11.tar.bz2'
        Marker = 'encoder.int8.onnx'
    },
    @{
        Name = 'kitten-nano-en-v0_1-fp16'
        Url = 'https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/kitten-nano-en-v0_1-fp16.tar.bz2'
        Marker = 'model.fp16.onnx'
    }
)

foreach ($item in $archives) {
    $destination = Join-Path $modelRoot $item.Name
    if (Test-Path (Join-Path $destination $item.Marker)) {
        Write-Host "Already installed: $($item.Name)"
        continue
    }

    $archive = Join-Path $env:TEMP ($item.Name + '.tar.bz2')
    Write-Host "Downloading $($item.Name)..."
    Invoke-WebRequest -Uri $item.Url -OutFile $archive
    # Extract aside and move into place, so an interrupted run is not mistaken for installed.
    $staging = Join-Path $modelRoot '.staging'
    if (Test-Path $staging) { Remove-Item -LiteralPath $staging -Recurse -Force }
    New-Item -ItemType Directory -Path $staging | Out-Null
    & tar.exe -xjf $archive -C $staging
    if ($LASTEXITCODE -ne 0) {
        throw "Could not extract $($item.Name)."
    }
    if (Test-Path $destination) { Remove-Item -LiteralPath $destination -Recurse -Force }
    Move-Item -LiteralPath (Join-Path $staging $item.Name) -Destination $destination
    Remove-Item -LiteralPath $staging -Recurse -Force
    Remove-Item -LiteralPath $archive -Force
    if (-not (Test-Path (Join-Path $destination $item.Marker))) {
        throw "The extracted model is incomplete: $($item.Name)."
    }
}

$speechDetector = Join-Path $modelRoot 'silero_vad.onnx'
if (-not (Test-Path $speechDetector)) {
    Invoke-WebRequest -Uri 'https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/silero_vad.onnx' -OutFile "$speechDetector.part"
    Move-Item -LiteralPath "$speechDetector.part" -Destination $speechDetector
}

$lexiconPath = Join-Path $modelRoot 'lexicon-en-us.txt'
if (-not (Test-Path $lexiconPath)) {
    Invoke-WebRequest -Uri 'https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/lexicon-en-us.txt' -OutFile "$lexiconPath.part"
    Move-Item -LiteralPath "$lexiconPath.part" -Destination $lexiconPath
}
$nyxieLexiconPath = Join-Path $modelRoot 'nyxie-lexicon.txt'
if (-not (Test-Path $nyxieLexiconPath)) {
    Copy-Item -LiteralPath $lexiconPath -Destination $nyxieLexiconPath
    Add-Content -LiteralPath $nyxieLexiconPath -Encoding utf8 -Value @(
        'nyxie || nˈ ɪ k s i',
        'mukul || mˈ uː k ʊ l'
    )
}

Write-Host "Voice models are installed under $modelRoot"
