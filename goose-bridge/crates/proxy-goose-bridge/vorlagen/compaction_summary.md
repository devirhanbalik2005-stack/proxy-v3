{# Proxy (AP 4.H, IK-1b): kürzere Fassung der Goose-Vorlage compaction_summary.md (Goose
   9cb35ed, Apache-2.0): nur die Felder, nach denen compaction_request.md fragt, ohne Code. #}
# Conversation Summary

{% if user_intent %}
## Task
{% for item in user_intent %}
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
{% endfor %}

{% endif %}
{% if errors_and_fixes %}
## Errors + Fixes
{% for item in errors_and_fixes %}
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
