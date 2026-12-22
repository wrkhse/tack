// Drives the generated client against fake-mcp.js and prints what each
// request settled to, as JSON.
const outcome = (promise) =>
  promise.then(
    (ok) => ({ ok }),
    (error) => ({ err: error.message }),
  );
const mcp = client();
const tools = await outcome(mcp.tools().then((all) => all.map((t) => t.name)));
const calls = [];
for (const say of ["hi", "fail", "again"]) {
  calls.push(
    await outcome(mcp.call("echo", { say }, { session: "s", id: say })),
  );
}
mcp.close();
console.log(JSON.stringify({ tools, calls }));
