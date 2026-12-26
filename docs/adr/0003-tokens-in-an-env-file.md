# 3. Tokens in a private `.env` file

Date: 2026-12-26

## Status

Accepted

## Context

Each server needs a personal access token, and Jira and Confluence issue separate ones. A token has
the full rights of its user. The agent that runs atldc can read files and environment variables of
that user, and tool output ends up in transcripts.

## Decision

1. **Tokens are in `.env` beside `config.toml`**, by default `~/.config/atldc/.env`, one line each:
   `ATLDC_<SERVER>_<JIRA|CONFLUENCE>_TOKEN=...`. In the server name `-` becomes `_`.
2. **atldc reads the file itself** and refuses it when other users have any access to it. It does
   not read tokens from its environment, nor a `.env` in the working directory.
3. **Server names are lower-case letters, digits and `-`.** Two names can then never share a
   variable, and so a token.
4. **Errors about either file name the line, never its text.**

## Consequences

- `config.toml` holds no secret and can be shared.
- One permission rule, on reading that one file, keeps an agent from opening the tokens. atldc
  cannot enforce it.
- The format is a subset of `.env`: no escapes, substitution or trailing comments.

## Alternatives rejected

- **Environment variables.** Every process the agent starts would inherit the tokens, and `env`
  would print them.
- **`.env` in the working directory.** It can be committed, and a cloned repository could bring its
  own.
- **The tokens in `config.toml`.** The file could then no longer be shared or shown.
