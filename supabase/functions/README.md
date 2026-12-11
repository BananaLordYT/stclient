# STClient Edge Functions

Storage is **Backblaze B2** (private bucket `stclient-files`, EU Central, S3 endpoint
`s3.eu-central-003.backblazeb2.com`). Database and auth are **Supabase**. Nothing else.

## Secrets (Supabase Dashboard -> Edge Functions -> Secrets)

| name | value |
|---|---|
| `B2_KEY_ID` | B2 application key ID with read/write access to `stclient-files` |
| `B2_APPLICATION_KEY` | the matching application key |
| `B2_BUCKET` | optional, default `stclient-files` |
| `B2_REGION` | optional, default `eu-central-003` |
| `CLEANUP_SECRET` | random string for `file-cleanup` |

`SUPABASE_URL` and `SUPABASE_SERVICE_ROLE_KEY` are provided automatically. Never put any of these in the launcher.

The old `R2_*` secrets are no longer read and can be deleted after B2 works.

## Deploy

```
supabase functions deploy upload-init      --no-verify-jwt
supabase functions deploy upload-complete  --no-verify-jwt
supabase functions deploy file-url         --no-verify-jwt
supabase functions deploy file-delete      --no-verify-jwt
supabase functions deploy file-cleanup     --no-verify-jwt
supabase functions deploy mc-login         --no-verify-jwt
supabase functions deploy account-register --no-verify-jwt
supabase functions deploy device-check     --no-verify-jwt
```

Every function verifies the caller itself; `--no-verify-jwt` only lets the new-style publishable key through.

## B2 bucket CORS

Not needed: the launcher is a native app, not a browser.
