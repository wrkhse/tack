# Helpers for every rule in Python, as lib/base.lua is for Lua. The files in this folder run in name order, each before the
# rule itself.


def words(text):
    """The words of a string as a set: words("a b") is {"a", "b"}."""
    return set(text.split())
