# Python's date in a bot chat's sandbox: date.today() is BOTMEM_DATE (YYYY-MM-DD), so a tool the bot runs stamps the chat's data-set date.
import datetime
import os

_day = os.environ.get("BOTMEM_DATE")
if _day:
    _fixed = datetime.date.fromisoformat(_day)

    class _ChatDate(datetime.date):
        @classmethod
        def today(cls):
            return _fixed

    datetime.date = _ChatDate
