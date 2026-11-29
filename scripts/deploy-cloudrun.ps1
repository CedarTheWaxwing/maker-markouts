# Build the image and deploy to Cloud Run (free tier friendly defaults).
# Prerequisites: Docker Desktop running, gcloud authenticated, prepare-deploy.ps1 done.
#
# Usage:
#   .\scripts\deploy-cloudrun.ps1 -ProjectId YOUR_GCP_PROJECT
# Optional:
#   .\scripts\deploy-cloudrun.ps1 -ProjectId YOUR_GCP_PROJECT -Region us-central1 -Service maker-markouts -Live

param(
    [Parameter(Mandatory = $true)][string]$ProjectId,
    [string]$Region = "us-central1",
    [string]$Service = "maker-markouts",
    [string]$Image = "",
    [switch]$Live
)

$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

if (-not (Test-Path "data\flint.db")) {
    throw "data\flint.db missing. Run .\scripts\prepare-deploy.ps1 first."
}

if (-not $Image) {
    $Image = "$Region-docker.pkg.dev/$ProjectId/flint/${Service}:latest"
}

Write-Host "Configuring gcloud project $ProjectId"
gcloud config set project $ProjectId
gcloud services enable run.googleapis.com artifactregistry.googleapis.com cloudbuild.googleapis.com --project $ProjectId

$repoExists = gcloud artifacts repositories describe flint --location=$Region --project=$ProjectId 2>$null
if (-not $repoExists) {
    Write-Host "Creating Artifact Registry repo flint in $Region"
    gcloud artifacts repositories create flint `
        --repository-format=docker `
        --location=$Region `
        --project=$ProjectId `
        --description="Flint markouts images"
}

Write-Host "Building and pushing $Image (Cloud Build)"
gcloud builds submit --tag $Image --project $ProjectId

$envArgs = @(
    "HOST=0.0.0.0",
    "DATABASE_URL=sqlite:///app/data/flint.db",
    "WEB_DIST=/app/web"
)
if ($Live) { $envArgs += "LIVE=1" }
$envCsv = $envArgs -join ","

Write-Host "Deploying Cloud Run service $Service"
gcloud run deploy $Service `
    --image $Image `
    --region $Region `
    --project $ProjectId `
    --platform managed `
    --allow-unauthenticated `
    --memory 512Mi `
    --cpu 1 `
    --min-instances 0 `
    --max-instances 1 `
    --port 8080 `
    --set-env-vars $envCsv

$url = gcloud run services describe $Service --region $Region --project $ProjectId --format="value(status.url)"
Write-Host "Public URL: $url"
Write-Host "Health: $url/api/health"
