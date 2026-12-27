/* GNU ld reads the segment name of `SEGMENT_START` as names in commands,
   where `.,` is one name, and then expects a `,`: a syntax error. With a
   space before the `,`, the segment is `.` (accept_name_arguments). */
x = SEGMENT_START(., 0);
