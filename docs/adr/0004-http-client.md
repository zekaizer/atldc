# 4. Blocking HTTP with ureq and rustls

Date: 2026-12-26

## Status

Accepted

## Context

A call makes a few requests, one after the other, and exits. The servers are on an intranet,
where the certificate often comes from a private CA, and atldc must run as one copied file. The
request carries a token that must reach no other host.

## Decision

1. **ureq 3 with rustls.** It is blocking and needs neither an async runtime nor the system's
   OpenSSL.
2. **Certificates are checked against the CAs of the system.** A server can name a `ca_file`
   instead, which is then the only CA trusted for it. There is no switch that turns the check off.
3. **Redirects are not followed.** They are reported with their target.
4. **A token that the server ignores is an error of its own.** With a wrong token, a
   search in Jira 9.12 succeeds with no results, and a page in Confluence 7.19 is missing (404). The
   header `X-AUSERNAME` then says `anonymous` or is absent. In that case atldc asks the server who
   the user is before it reports the answer. Before a write it always asks: a server that takes the
   token for none can let anyone write, and the page would then have no author.
5. **Exit codes:** 0 done, 1 failed, 2 refused with nothing changed, 3 token not accepted, 4 not found
   or not visible, 5 rate limit.
6. **`--json` prints `{"server": ..., "response": ...}`**, where the response is what the server
   sent. For a write, `simplified` says what the body lost in the conversion, and a preview has
   `request` in place of `response`, and in `attachments` the files that go with it. atldc defines
   no schema of its own.
7. **A change is repeated only after a 429**, which says that the server did not process it. When no
   answer comes, or a 5xx, the page or issue may exist all the same. atldc says so and leaves the
   check to the caller, as a second POST would make a duplicate.
8. **A write with images takes several requests, and what a failure leaves is named, not removed.**
   A page is a draft until its images are attached, so nobody sees it without them. A comment comes
   after its images. An issue comes before them, as it has no key until then. With collaborative
   editing off, Confluence 9.2 takes a draft but answers 404 when it is to be published. atldc then
   deletes this draft and creates the page before its images, as with an issue.

## Consequences

- rustls brings aws-lc, so a build needs a C compiler.
- A base URL that only redirects, such as `http` to `https`, has to be corrected in the config.
- Behind a proxy that drops `X-AUSERNAME`, every read takes one more request.
- Every write takes one request more than the POST, and one or two more for each image.
- With collaborative editing off, a new page is seen without its images until they are attached, and
  each image is sent twice.

## Alternatives rejected

- **reqwest.** It brings an async runtime for requests that never overlap.
- **OpenSSL through native-tls.** The binary would depend on the version on each machine.
