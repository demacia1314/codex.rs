# Optional. Include in the iOS HTTPS server only, before its final 404.
# Keep each public release as a read-only directory under downloads/.
location = /downloads { return 308 /downloads/; }
location = /downloads/ {
    limit_except GET { deny all; }
    root /srv/codex-rs-downloads;
    disable_symlinks on;
    default_type text/html;
    try_files /downloads/index.html =404;
    add_header Cache-Control "no-cache" always;
    add_header X-Content-Type-Options nosniff always;
    add_header Referrer-Policy no-referrer always;
    add_header Content-Security-Policy "default-src 'none'; style-src 'unsafe-inline'; img-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'" always;
}
# Publish this pointer atomically, after checking the versioned downloads.
location = /downloads/codex-rs-stable.txt {
    limit_except GET { deny all; }
    root /srv/codex-rs-downloads;
    disable_symlinks on;
    default_type text/plain;
    gzip off;
    try_files $uri =404;
}
location ~ ^/downloads/v[0-9]+\.[0-9]+\.[0-9]+/[A-Za-z0-9][A-Za-z0-9._-]*$ {
    limit_except GET { deny all; }
    root /srv/codex-rs-downloads;
    disable_symlinks on;
    try_files $uri =404;
    types {
        application/vnd.android.package-archive apk;
        application/gzip gz;
        application/zip zip;
        text/plain txt sha256;
    }
    gzip off;
    default_type application/octet-stream;
    add_header Content-Disposition attachment;
    add_header Cache-Control "public, max-age=31536000, immutable";
    add_header X-Content-Type-Options nosniff always;
    add_header Referrer-Policy no-referrer always;
    add_header Content-Security-Policy "default-src 'none'; frame-ancestors 'none'; sandbox" always;
}
