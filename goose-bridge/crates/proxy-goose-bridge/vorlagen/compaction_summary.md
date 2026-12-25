{# Proxy (AP 4.H, IK-1b; AP 4.K-e, E-V3): kürzere Fassung der Goose-Vorlage
   compaction_summary.md (Goose 9cb35ed, Apache-2.0). Sie zeigt jedes Feld, das Goose einliest, auch
   `user_messages`, nach dem compaction_request.md nicht fragt. Der Filter code_fence stammt von
   Goose: Code kann seinen Block nicht verlassen. #}
# Conversation Summary

{% if user_intent %}
## Task
{% for item in user_intent %}
- {{ item }}
{% endfor %}

{% endif %}
{% if technical_concepts %}
## Findings
{% for item in technical_concepts %}
- {{ item }}
{% endfor %}

{% endif %}
{% if files %}
## Files
{% for file in files %}
{% if file.path %}
- {{ file.path }}: {{ file.summary }}
{% else %}
- {{ file.summary }}
{% endif %}
{% if file.key_code %}
{{ file.key_code | code_fence }}
{% endif %}
{% endfor %}

{% endif %}
{% if errors_and_fixes %}
## Errors + Fixes
{% for item in errors_and_fixes %}
- {{ item }}
{% endfor %}

{% endif %}
{% if problem_solving %}
## Failed Attempts
{% for item in problem_solving %}
- {{ item }}
{% endfor %}

{% endif %}
{% if user_messages %}
## User Messages
{% for item in user_messages %}
- {{ item }}
{% endfor %}

{% endif %}
{% if pending_tasks %}
## Pending Tasks
{% for item in pending_tasks %}
- {{ item }}
{% endfor %}

{% endif %}
{% if current_work %}
## Current Work
{{ current_work }}

{% endif %}
{% if next_step %}
## Next Step
{{ next_step }}
{% endif %}
