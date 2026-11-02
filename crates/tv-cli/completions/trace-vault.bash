# bash completion for trace-vault (generated, deterministic)
_trace_vault() {
  local cur prev
  COMPREPLY=()
  cur="${COMP_WORDS[COMP_CWORD]}"
  prev="${COMP_WORDS[COMP_CWORD-1]}"
  local cmds="init config status discover ingest sync watch enroll enrollment unenroll verify doctor conformance adapters rebuild search sessions session lineage repositories files usage context-pack export backup restore gc retention completions support-bundle encrypt-key delete tombstones"
  if [[ ${COMP_CWORD} -eq 1 ]]; then
    COMPREPLY=( $(compgen -W "${cmds}" -- ${cur}) )
    return 0
  fi
  case "${COMP_WORDS[1]}" in
    ingest|discover) COMPREPLY=( $(compgen -W "--root --provider --no-rebuild --json --ndjson --vault --lock-timeout" -- ${cur}) ) ;;
    export|backup|restore) COMPREPLY=( $(compgen -W "--out --from --to --include-raw --include-key --json --ndjson --vault --lock-timeout" -- ${cur}) ) ;;
    encrypt-key) COMPREPLY=( $(compgen -W "--key-file --keychain --keychain-service --keychain-account --status --reencrypt --dry-run --json --ndjson --vault --lock-timeout" -- ${cur}) ) ;;
    *) COMPREPLY=( $(compgen -W "--json --ndjson --vault --lock-timeout --help" -- ${cur}) ) ;;
  esac
}
complete -F _trace_vault trace-vault
