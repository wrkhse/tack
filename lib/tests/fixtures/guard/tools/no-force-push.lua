function tool_before(ctx, seen)
  if (seen.input.command or ""):find("git push --force", 1, true) then return "Ask before a force push." end
end
